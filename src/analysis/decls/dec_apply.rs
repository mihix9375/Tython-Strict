//! Decorator type evaluation, return-type propagation, and decorated method updates (`#37`, `#102`, `#112`).

use std::collections::{HashMap, HashSet};

use crate::analysis::builtins::BUILTIN_DECORATORS;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::decls::dataclass::is_dc_dec;
use crate::analysis::expr::call_extra::unify_tv;
use crate::analysis::expr::check::check_expr;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::type_subst::{collect_class_members, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{FieldSpec, ParamKind, TType};

fn is_stdlib_dec_expr(dec: &Expr, ctx: &CheckContext) -> bool
{
    if is_dc_dec(dec, &ctx.dc_aliases) { return true; }
    let target = match &dec.kind { ExprKind::Call { func, .. } => func.as_ref(), _ => dec };
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            if matches!(id.as_str(), "cache" | "lru_cache" | "wraps" | "total_ordering" | "overload" | "final" | "unique" | "abstractmethod")
            {
                return ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| s.kind == SymbolKind::Import);
            }
            BUILTIN_DECORATORS.contains(&id.as_str())
        }
        ExprKind::Attribute { attr, .. } => matches!(attr.as_str(), "setter" | "deleter" | "cache" | "lru_cache" | "wraps" | "total_ordering" | "overload" | "final" | "unique" | "abstractmethod"),
        _ => false,
    }
}

fn is_lru_cache_dec(dec: &Expr, ctx: &CheckContext) -> bool
{
    let target = match &dec.kind { ExprKind::Call { func, .. } => func.as_ref(), _ => dec };
    match &target.kind
    {
        ExprKind::Name(id) => matches!(id.as_str(), "cache" | "lru_cache")
            && ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| s.kind == SymbolKind::Import),
        ExprKind::Attribute { attr, .. } => matches!(attr.as_str(), "cache" | "lru_cache"),
        _ => false,
    }
}

/// Evaluate decorators bottom-up (`#37`, `#172`), returning `(transformed_type, used_user_decorator)`.
pub(crate) fn apply_decorators(decorators: &[Expr], mut cur: TType, ctx: &mut CheckContext) -> (TType, bool)
{
    let mut used_user = false;
    for dec in decorators.iter().rev()
    {
        if is_stdlib_dec_expr(dec, ctx)
        {
            if let ExprKind::Call { args, keywords, .. } = &dec.kind
            {
                for a in args { check_expr(a, ctx, None); }
                for (_, kv) in keywords { check_expr(kv, ctx, None); }
            }
            if is_lru_cache_dec(dec, ctx)
            {
                if let TType::Func(mut f) = cur { f.is_lru_wrapped = true; cur = TType::Func(f); used_user = true; }
            }
            continue;
        }
        used_user = true;
        let dec_t = resolve_type(&check_expr(dec, ctx, None), &ctx.type_env);
        cur = apply_single_dec(dec, &dec_t, &cur, ctx);
        crate::analysis::effects::invalidate_decorator(dec, ctx);
    }
    (cur, used_user)
}

/// Persist a user-decorator-transformed method signature or non-callable attribute on `cls_id` (`#112`, `#142`).
pub(crate) fn update_decorated_method(cls_id: &str, method_name: &str, is_st: bool, is_cl: bool, new_ty: &TType, ctx: &mut CheckContext)
{
    let Some(TType::Class(mut cls_t)) = ctx.type_env.get(cls_id).cloned() else { return; };
    if let TType::Func(mut ft) = resolve_type(new_ty, &ctx.type_env)
    {
        if !is_st
        {
            if let Some(p0) = ft.params.first_mut()
            {
                if p0.name == "p0" { p0.name = if is_cl { "cls" } else { "self" }.to_string(); }
            }
        }
        if let Some((_, slot)) = cls_t.methods.iter_mut().find(|(mn, _)| mn == method_name) { *slot = ft; }
        else { cls_t.methods.push((method_name.to_string(), ft)); }
    }
    else
    {
        let is_priv = cls_t.private_methods.contains(method_name);
        cls_t.methods.retain(|(mn, _)| mn != method_name);
        cls_t.static_methods.remove(method_name);
        cls_t.class_methods.remove(method_name);
        cls_t.private_methods.remove(method_name);
        cls_t.attrs.retain(|a| a.name != method_name);
        cls_t.attrs.push(FieldSpec::with_default(method_name.to_string(), new_ty.clone(), true, is_priv, true));
    }
    let cls_name = cls_t.name.clone();
    let ct = TType::Class(cls_t);
    ctx.type_env.insert(cls_id.to_string(), ct.clone());
    if ctx.type_env.get(&cls_name).is_none_or(|t| matches!(t, TType::Class(c) if c.def_id == cls_id)) { ctx.type_env.insert(cls_name.clone(), ct.clone()); }
    if let Some(existing) = ctx.scopes.lookup(ctx.scope, &cls_name).cloned()
    {
        ctx.scopes.redefine(ctx.scope, Symbol::new(cls_name, TType::Type(Box::new(ct)), SymbolKind::Class, existing.line, existing.col, existing.is_private));
    }
}

fn apply_single_dec(dec: &Expr, dec_t: &TType, cur: &TType, ctx: &mut CheckContext) -> TType
{
    match dec_t
    {
        TType::Never => TType::Never,
        TType::Unknown => TType::Unknown,
        TType::Func(df) =>
        {
            let Some(p0) = df.params.first() else { ctx.expr_error(dec, "TY204", "Decorator takes 0 arguments"); return TType::Unknown; };
            if matches!(p0.kind, ParamKind::KwOnly | ParamKind::KwArgs)
            {
                ctx.expr_error(dec, "TY204", "Decorator cannot take positional target");
                return TType::Unknown;
            }
            let (mut map, mut locked) = (HashMap::new(), HashSet::new());
            if !df.type_params.is_empty() { unify_tv(&p0.ty, cur, &mut map, &mut locked, false, &ctx.type_env); }
            let exp0 = if map.is_empty() { p0.ty.clone() } else { substitute_type_vars(&p0.ty, &map) };
            if !is_assignable(cur, &exp0, &ctx.type_env)
            {
                ctx.expr_error(dec, "TY204", format!("Decorator expects '{}', got '{}'", format_type(&exp0), format_type(cur)));
            }
            if df.params[1..].iter().any(|p| !p.has_default && !matches!(p.kind, ParamKind::VarArgs | ParamKind::KwArgs))
            {
                ctx.expr_error(dec, "TY204", "Decorator requires additional args");
            }
            if map.is_empty() { (*df.ret).clone() } else { substitute_type_vars(&df.ret, &map) }
        }
        TType::Type(inner) =>
        {
            let res = resolve_type(inner, &ctx.type_env);
            if let TType::Class(_) = &res
            {
                if let Some(init) = collect_class_members(&res, &ctx.type_env).1.get("__init__")
                {
                    if strip_self_for(init, false).params.first().is_some_and(|p0| !is_assignable(cur, &p0.ty, &ctx.type_env))
                    {
                        ctx.expr_error(dec, "TY204", "Class decorator '__init__' incompatible with target");
                    }
                }
                return res;
            }
            ctx.expr_error(dec, "TY204", format!("Decorator '{}' is not callable", format_type(dec_t)));
            TType::Unknown
        }
        _ => { ctx.expr_error(dec, "TY204", format!("Decorator '{}' is not callable", format_type(dec_t))); TType::Unknown }
    }
}
