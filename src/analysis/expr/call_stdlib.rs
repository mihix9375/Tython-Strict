//! Special typing/stdlib call handlers (`typing.cast`, `functools.partial`, `asyncio.gather`) and `TypeAlias` helper (`#304`).

use std::collections::BTreeSet;

use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::scope::SymbolKind;
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, TypeNode};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FuncType, ParamKind, TType};

/// Return `true` if `ann` is `TypeAlias` / `typing.TypeAlias` / `typing_extensions.TypeAlias`.
pub(crate) fn is_type_alias_ann(ann: &TypeNode) -> bool
{
    matches!(ann, TypeNode::Named { name, args, .. } if args.is_empty() && matches!(crate::analysis::modules::pyi::types::strip_typing_prefix(name), "TypeAlias"))
}

fn match_stdlib_fn(func: &Expr, ctx: &CheckContext) -> Option<&'static str>
{
    match &func.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            let ExprKind::Name(m) = &value.kind else { return None; };
            let TType::Module(md) = resolve_type(&ctx.lookup_var(m)?, &ctx.type_env) else { return None; };
            match (md.name.as_str(), attr.as_str())
            {
                ("typing", "cast") => Some("cast"),
                ("functools", "partial") => Some("partial"),
                ("asyncio", "gather") => Some("gather"),
                _ => None,
            }
        }
        ExprKind::Name(id) if matches!(id.as_str(), "cast" | "partial" | "gather")
            && ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| s.kind == SymbolKind::Import) =>
            match id.as_str() { "cast" => Some("cast"), "partial" => Some("partial"), _ => Some("gather") },
        _ => None,
    }
}

/// Handle `typing.cast`, `functools.partial`, and `asyncio.gather` calls (`#304`).
pub(super) fn try_check_stdlib_call(
    func: &Expr, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> Option<TType>
{
    let kind = match_stdlib_fn(func, ctx)?;
    Some(match kind
    {
        "cast" => check_typing_cast(call, args, keywords, ctx),
        "partial" => check_partial(call, args, keywords, ctx),
        _ => check_asyncio_gather(args, keywords, ctx),
    })
}

fn check_typing_cast(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 2 || !keywords.is_empty()
    {
        for a in args { check_expr(a, ctx, None); }
        ctx.expr_error(call, "TY204", "typing.cast() expects exactly 2 positional arguments");
        return TType::Unknown;
    }
    check_expr(&args[1], ctx, None);
    let empty_tp = BTreeSet::new();
    if let Some(tn) = crate::analysis::decls::base_bind::expr_to_type_node(&args[0])
    {
        let mut ignored = Vec::new();
        let t = resolve_type_node(&tn, &ctx.type_env, &mut ignored, &ctx.filename, &empty_tp, None);
        if !matches!(t, TType::Error) { return t; }
    }
    resolve_type_expr(&args[0], ctx).unwrap_or_else(|| { ctx.expr_error(&args[0], "TY204", "Invalid type argument to cast()"); TType::Unknown })
}

fn check_partial(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let Some(first) = args.first() else { ctx.expr_error(call, "TY204", "functools.partial() requires a callable"); return TType::Never; };
    let ft = resolve_type(&check_expr(first, ctx, None), &ctx.type_env);
    let fn_t = match ft
    {
        TType::Func(f) => f,
        TType::Type(inner) => match resolve_type(&inner, &ctx.type_env)
        {
            TType::Class(_) => crate::analysis::type_subst::collect_class_members(&inner, &ctx.type_env).1.get("__init__")
                .map(|m| { let mut f = crate::types::struct_sub::strip_self_for(m, false); f.ret = inner.clone(); f })
                .unwrap_or_else(|| FuncType::simple(vec![], *inner)),
            _ => { ctx.expr_error(first, "TY204", "functools.partial() target is not callable"); return TType::Unknown; }
        },
        TType::Class(_) | TType::Interface(_) => match crate::types::protocols::callable_sig(&ft, &ctx.type_env)
        {
            Some(f) => f,
            None => { ctx.expr_error(first, "TY204", "functools.partial() target is not callable"); return TType::Unknown; }
        },
        _ => { for a in &args[1..] { check_expr(a, ctx, None); } for (_, kv) in keywords { check_expr(kv, ctx, None); } return TType::Unknown; }
    };
    let (mut rem, mut bound_idx, mut pos_cur) = (fn_t.params.clone(), BTreeSet::new(), 0usize);
    for a in &args[1..]
    {
        let at = check_expr(a, ctx, None);
        if let Some(p) = fn_t.params.get(pos_cur)
        {
            if !matches!(p.kind, ParamKind::VarArgs | ParamKind::KwOnly | ParamKind::KwArgs)
            {
                if !is_assignable(&at, &p.ty, &ctx.type_env) { ctx.expr_error(a, "TY204", format!("Argument '{}' incompatible with '{}'", format_type(&at), format_type(&p.ty))); }
                bound_idx.insert(pos_cur); pos_cur += 1;
            }
        }
    }
    for (kn, kv) in keywords
    {
        let kt = check_expr(kv, ctx, None);
        if let Some(name) = kn
        {
            if let Some(idx) = fn_t.params.iter().position(|p| p.name == *name && p.kind != ParamKind::PosOnly)
            {
                if !is_assignable(&kt, &fn_t.params[idx].ty, &ctx.type_env) { ctx.expr_error(kv, "TY204", format!("Argument '{}' incompatible with '{}'", format_type(&kt), format_type(&fn_t.params[idx].ty))); }
                rem[idx].has_default = true;
            }
        }
    }
    let final_ps = rem.into_iter().enumerate().filter_map(|(i, p)| (!bound_idx.contains(&i)).then_some(p)).collect();
    TType::Func(FuncType { params: final_ps, ret: fn_t.ret, type_params: fn_t.type_params, is_async: fn_t.is_async, any_params: fn_t.any_params, is_lru_wrapped: false, orderable_tps: fn_t.orderable_tps, overloads: Vec::new(), param_spec: fn_t.param_spec, tp_bounds: fn_t.tp_bounds })
}

fn check_asyncio_gather(args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    for (_, kv) in keywords { check_expr(kv, ctx, None); }
    let (mut elems, mut has_star) = (Vec::new(), false);
    for a in args
    {
        let (target, is_st) = match &a.kind { ExprKind::Starred(i) => (i.as_ref(), true), _ => (a, false) };
        let at = resolve_type(&check_expr(target, ctx, None), &ctx.type_env);
        let inner = match at
        {
            TType::Awaitable(i) => *i,
            TType::Class(c) if matches!(c.def_id.as_str(), "stdlib::Task" | "stdlib::Future") => c.type_args.first().cloned().unwrap_or(TType::Unknown),
            TType::List(e) | TType::Sequence(e) | TType::Iterable(e) if is_st => match resolve_type(&e, &ctx.type_env) { TType::Awaitable(i) => *i, o => o },
            TType::Unknown | TType::Never => at,
            other => { ctx.expr_error(target, "TY204", format!("asyncio.gather() expects awaitable, got '{}'", format_type(&other))); TType::Unknown }
        };
        if is_st { has_star = true; }
        elems.push(inner);
    }
    if has_star { TType::Awaitable(Box::new(TType::List(Box::new(if elems.is_empty() { TType::Unknown } else { make_union(elems) })))) }
    else { TType::Awaitable(Box::new(TType::Tuple { elems, variadic: false })) }
}
