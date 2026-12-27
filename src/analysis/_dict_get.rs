//! Iterable element extraction and `dict.get()` checking for Tython.

use std::collections::{HashMap, HashSet};

use crate::analysis::_call_inval_ext::is_key_preserving_call;

use crate::analysis::_ops_check::widen_literal;
use crate::analysis::builtins::{is_possibly_none, resolve_type_expr};
use crate::analysis::call_check::check_call_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::filter_type;
use crate::analysis::type_subst::collect_class_members;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FieldSpec, Primitive, TType};

fn single_iter_elem(ty: &TType, env: &TypeEnv, seen: &mut HashSet<String>) -> Option<TType>
{
    if let TType::TypeRef(r) = ty { if !seen.insert(r.clone()) { return None; } }
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::DictView(e) => Some(*e),
        TType::Dict(k, _) => Some(*k),
        TType::Mapping(kv) => Some(kv.0),
        TType::Range | TType::Primitive(Primitive::Bytes) => Some(TType::int()),
        TType::TypedDict(_) | TType::Primitive(Primitive::Str) => Some(TType::str()),
        TType::Tuple { elems, .. } => Some(if elems.is_empty() { TType::Never } else { make_union(elems) }),
        TType::Union(ms) =>
        {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms { out.push(single_iter_elem(&m, env, seen)?); }
            Some(make_union(out))
        }
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let (_, methods) = collect_class_members(&other, env);
            let iter_fn = methods.get("__iter__")?;
            let ret = resolve_type(&iter_fn.ret, env);
            match ret
            {
                TType::Iterator(e) | TType::Iterable(e) | TType::List(e)
                | TType::Set(e) | TType::DictView(e) => Some(*e),
                it_cls @ (TType::Class(_) | TType::Interface(_)) =>
                {
                    let (_, im) = collect_class_members(&it_cls, env);
                    Some((*im.get("__next__")?.ret).clone())
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Extract element type of an iterable or emit `TY205`/`TY206`/`TY204`.
pub(crate) fn iter_elem_type(ty: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = widen_literal(&resolve_type(ty, &ctx.type_env));
    if matches!(res, TType::Never) { return TType::Never; }
    let has_unk = matches!(res, TType::Unknown)
        || matches!(&res, TType::Union(ms) if ms.iter().any(|m| matches!(resolve_type(m, &ctx.type_env), TType::Unknown)));
    if has_unk
    {
        ctx.expr_error(expr, "TY205", "Cannot iterate over 'unknown' without narrowing");
        return TType::Unknown;
    }
    if is_possibly_none(&res)
    {
        ctx.expr_error(expr, "TY206", format!("Cannot iterate over possibly None '{}'", format_type(&res)));
        return TType::Unknown;
    }
    if let Some(elem) = single_iter_elem(&res, &ctx.type_env, &mut HashSet::new()) { crate::analysis::_implicit_inval::invalidate_iter_access(&res, expr, false, ctx); return elem; }
    ctx.expr_error(expr, "TY204", format!("Type '{}' is not iterable", format_type(&res)));
    TType::Unknown
}

fn check_dict_default(def_expr: &Expr, val_t: &TType, ctx: &mut CheckContext) -> TType
{
    let (prev_d, prev_et, prev_f, prev_u) = (std::mem::take(&mut ctx.diagnostics), std::mem::take(&mut ctx.expr_types), ctx.facts.clone(), ctx.unassigned.clone());
    let probed = check_expr(def_expr, ctx, Some(val_t));
    if ctx.diagnostics.is_empty() && is_assignable(&probed, val_t, &ctx.type_env)
    {
        ctx.diagnostics = prev_d;
        let new_et = std::mem::replace(&mut ctx.expr_types, prev_et);
        ctx.expr_types.extend(new_et);
        return val_t.clone();
    }
    ctx.diagnostics = prev_d; ctx.expr_types = prev_et; ctx.facts = prev_f; ctx.unassigned = prev_u;
    let dt = check_expr(def_expr, ctx, None);
    make_union(vec![val_t.clone(), dt])
}

/// Special-case `dict.get()`, `dict.pop()`, and `TypedDictShape.get()` for accurate optional/default return types.
pub(crate) fn check_dict_get(
    call: &Expr, recv_expr: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    is_pop: bool, ctx: &mut CheckContext,
) -> Option<TType>
{
    let mname = if is_pop { "pop" } else { "get" };
    let raw = check_expr(recv_expr, ctx, None);
    let recv = resolve_type(&raw, &ctx.type_env);
    if matches!(recv, TType::Never) { return Some(TType::Never); }
    if matches!(recv, TType::Unknown) { ctx.expr_error(recv_expr, "TY205", format!("Cannot access '.{mname}' on 'unknown'")); return Some(TType::Never); }
    if is_possibly_none(&recv) { ctx.expr_error(recv_expr, "TY206", format!("Cannot access '.{mname}' on possibly None value")); return Some(TType::Never); }
    let ok_recv = if is_pop { matches!(recv, TType::Dict(_, _)) } else { matches!(recv, TType::Dict(_, _) | TType::Mapping(_) | TType::TypedDict(_)) };
    if !ok_recv { return None; }
    if !(1..=2).contains(&args.len()) || !keywords.is_empty()
    {
        ctx.expr_error(call, "TY204", format!("dict.{mname}() expects 1 or 2 positional arguments"));
        return Some(TType::Never);
    }
    let key_t = check_expr(&args[0], ctx, None);
    let has_def = args.len() == 2;
    let out = match recv
    {
        TType::Dict(k, v) =>
        {
            if !is_assignable(&key_t, &k, &ctx.type_env) { ctx.expr_error(&args[0], "TY204", format!("Invalid dict key type '{}'", format_type(&key_t))); }
            if has_def { check_dict_default(&args[1], &v, ctx) } else if is_pop { *v } else { make_union(vec![*v, TType::none()]) }
        }
        TType::Mapping(kv) =>
        {
            if !is_assignable(&key_t, &kv.0, &ctx.type_env) { ctx.expr_error(&args[0], "TY204", format!("Invalid mapping key type '{}'", format_type(&key_t))); }
            if has_def { check_dict_default(&args[1], &kv.1, ctx) } else { make_union(vec![kv.1, TType::none()]) }
        }
        TType::TypedDict(shape) =>
        {
            let def_t = if has_def { check_expr(&args[1], ctx, None) } else { TType::none() };
            let ExprKind::Str(key_s) = &args[0].kind else { ctx.expr_error(&args[0], "TY207", "TypedDict .get() key must be a string literal"); return Some(TType::Never); };
            let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
            let Some(spec) = f_map.get(key_s.as_str()) else { ctx.expr_error(&args[0], "TY207", format!("Unknown key '{key_s}' on {}", shape.name.as_deref().unwrap_or("dict shape"))); return Some(TType::Never); };
            make_union(vec![spec.ty.clone(), def_t])
        }
        _ => return None,
    };
    crate::analysis::_implicit_inval::invalidate_nested_dunders(&key_t, &["__hash__", "__eq__"], ctx);
    Some(out)
}

/// Check `await expr`: require `ctx.in_async` and unwrap `Awaitable[T]` (`#35`).
pub(crate) fn check_await(sub: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if !ctx.in_async { ctx.expr_error(expr, "TY204", "'await' outside async function"); }
    let res = resolve_type(&check_expr(sub, ctx, None), &ctx.type_env);
    match res
    {
        TType::Never => TType::Never,
        TType::Awaitable(inner) => *inner,
        TType::Union(ms) if ms.iter().all(|m| matches!(resolve_type(m, &ctx.type_env), TType::Awaitable(_))) =>
            make_union(ms.into_iter().filter_map(|m| if let TType::Awaitable(i) = resolve_type(&m, &ctx.type_env) { Some(*i) } else { None }).collect()),
        other => { ctx.expr_error(expr, "TY204", format!("Type '{}' is not awaitable", format_type(&other))); TType::Never }
    }
}

/// Check call expression and run post-call dict invalidation (`#26`) & impossible `isinstance` (`#9`).
pub(crate) fn check_call_and_post(
    expr: &Expr, func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    let res = check_call_expr(expr, func, args, keywords, ctx, expected);
    if !is_key_preserving_call(func, args, keywords, ctx)
    {
        let drop_ds: Vec<String> = ctx.facts.dict_keys.keys().filter(|d| crate::analysis::_dict_mutators::call_may_mutate_dict(func, args, keywords, d, ctx)).cloned().collect();
        for d in drop_ds { ctx.facts.dict_keys.remove(&d); }
        crate::analysis::_closure_inval::invalidate_call_vars_full(func, args, keywords, expr.span, ctx);
    }
    else { crate::analysis::_closure_inval::check_closure_unbound_reads(func, args, keywords, expr.span, ctx); }
    if let ExprKind::Attribute { value, attr } = &func.kind { if matches!(attr.as_str(), "pop" | "clear" | "popitem") { if let ExprKind::Name(d) = &value.kind { ctx.facts.dict_keys.remove(d); } } }
    if let ExprKind::Name(fn_name) = &func.kind
    {
        if fn_name == "isinstance" && args.len() == 2 && keywords.is_empty()
        {
            if let Some(arg_t) = ctx.expr_types.get(&args[0].id).cloned()
            {
                let cur_r = resolve_type(&arg_t, &ctx.type_env);
                if !matches!(cur_r, TType::Unknown | TType::Never | TType::TypeVar { .. })
                {
                    if let Some(tgt) = resolve_type_expr(&args[1], ctx)
                    {
                        if matches!(filter_type(&cur_r, &tgt, &ctx.type_env, true), TType::Never)
                        {
                            ctx.expr_error(expr, "TY204", format!("Impossible isinstance check: '{}' is never '{}'", format_type(&cur_r), format_type(&tgt)));
                        }
                    }
                }
            }
        }
    }
    res
}
