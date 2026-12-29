//! Higher-order builtin calls (`map`, `filter`, `sorted`, `list.sort`, `min`, `max`).

use std::collections::{HashMap, HashSet};

use crate::analysis::builtins::{is_possibly_none, strip_self};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_helpers::check_key_callable;
use crate::analysis::expr::call_extra::unify_tv;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::cmp::{can_order_pair, is_self_orderable};
use crate::analysis::expr::dict_get::iter_elem_type;
use crate::analysis::expr::expected::check_with_default;
use crate::analysis::expr::ops::{flatten_members, widen_literal};
use crate::analysis::type_subst::{collect_class_bundle, collect_class_members, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FuncType, ParamKind, ParamType, Primitive, TType};

fn resolve_callable_ty(ty: &TType, env: &TypeEnv) -> Option<FuncType>
{
    match ty
    {
        TType::Func(f) => Some(f.clone()),
        TType::Class(_) | TType::Interface(_) =>
        {
            let b = collect_class_bundle(ty, env);
            b.methods.get("__call__").map(|m| strip_self_for(m, b.static_methods.contains("__call__")))
        }
        _ => None,
    }
}

fn key_expected(elem: &TType) -> TType
{
    TType::Func(FuncType { params: vec![ParamType::with_kind("p0", elem.clone(), false, ParamKind::PosOnly)], ret: Box::new(TType::Unknown), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() })
}

fn check_key_arg(kw_val: &Expr, elem: &TType, call_desc: &str, ctx: &mut CheckContext) -> TType
{
    let exp = key_expected(elem);
    let kt = resolve_type(&check_expr(kw_val, ctx, Some(&exp)), &ctx.type_env);
    if let Some(f) = resolve_callable_ty(&kt, &ctx.type_env)
    {
        return check_key_callable(&f, kw_val, elem, call_desc, ctx);
    }
    match kt
    {
        TType::Primitive(Primitive::None) => elem.clone(),
        TType::Type(inner) => *inner,
        TType::Unknown => { ctx.expr_error(kw_val, "TY205", format!("Cannot pass 'unknown' key to {call_desc}()")); TType::Never }
        TType::Never => TType::Never,
        other => { ctx.expr_error(kw_val, "TY204", format!("{call_desc}() key must be callable, got '{}'", format_type(&other))); TType::Never }
    }
}

/// Check `sorted(it, *, key=None, reverse=False)` with contextual key inference and orderability.
pub(crate) fn check_sorted(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 1 { ctx.expr_error(call, "TY204", "sorted() takes exactly 1 positional argument"); return TType::List(Box::new(TType::Unknown)); }
    let first_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
    let elem = if matches!(first_t, TType::Never | TType::Error) { first_t.clone() } else { iter_elem_type(&first_t, &args[0], ctx) };
    let key_t = check_sort_kws(&elem, "sorted", keywords, ctx);
    if !matches!(first_t, TType::Unknown | TType::Never | TType::Error) && !matches!(key_t, TType::Never | TType::Error) && !is_self_orderable(&key_t, &ctx.type_env)
    {
        ctx.expr_error(call, "TY204", format!("Cannot order elements of type '{}' in sorted()", format_type(&key_t)));
    }
    TType::List(Box::new(elem))
}

/// Check `xs.sort(*, key=None, reverse=False)` on an already-evaluated receiver type.
pub(crate) fn check_list_sort_on(
    recv: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> Option<TType>
{
    let TType::List(elem) = recv else { return None; };
    if !args.is_empty() { ctx.expr_error(call, "TY204", "list.sort() takes no positional arguments"); }
    let key_t = check_sort_kws(elem, "list.sort", keywords, ctx);
    if !matches!(key_t, TType::Never) && !is_self_orderable(&key_t, &ctx.type_env)
    {
        ctx.expr_error(call, "TY204", format!("Cannot order elements of type '{}' in list.sort()", format_type(&key_t)));
    }
    Some(TType::none())
}

fn check_sort_kws(elem: &TType, label: &str, keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let mut key_t = elem.clone();
    for (k, v) in keywords
    {
        match k.as_deref()
        {
            Some("key") => key_t = check_key_arg(v, elem, label, ctx),
            Some("reverse") =>
            {
                let rt = check_expr(v, ctx, Some(&TType::bool()));
                if !is_assignable(&rt, &TType::bool(), &ctx.type_env) { ctx.expr_error(v, "TY204", format!("{label}() reverse must be bool")); }
            }
            _ => { check_expr(v, ctx, None); ctx.expr_error(v, "TY204", format!("Unexpected keyword in {label}()")); }
        }
    }
    key_t
}

/// Check `min(...)` / `max(...)` with comparability checks and contextual `key=`/`default=` inference.
pub(crate) fn check_minmax(
    name: &str, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if args.is_empty() { ctx.expr_error(call, "TY204", format!("{name}() expects at least 1 argument")); return TType::Never; }
    let is_iter = args.len() == 1;
    let (item_t, res_t, first_unk) = if is_iter
    {
        let t0 = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
        let el = if matches!(t0, TType::Never | TType::Error) { t0.clone() } else { iter_elem_type(&t0, &args[0], ctx) };
        (el.clone(), el, matches!(t0, TType::Unknown))
    }
    else
    {
        let ts: Vec<TType> = args.iter().map(|a| { let raw = check_expr(a, ctx, None); widen_literal(&if matches!(&raw, TType::TypeRef(n) if n == "object") { raw } else { resolve_type(&raw, &ctx.type_env) }) }).collect();
        let u = make_union(ts);
        (u.clone(), u, false)
    };
    let (mut def_out, mut key_t) = (None, item_t.clone());
    for (k, v) in keywords
    {
        if k.as_deref() == Some("default") && is_iter { def_out = Some(check_with_default(v, &res_t, expected, ctx)); }
        else if k.as_deref() == Some("key") { key_t = check_key_arg(v, &item_t, name, ctx); }
        else { check_expr(v, ctx, None); ctx.expr_error(v, "TY204", format!("Unexpected keyword in {name}()")); }
    }
    if !matches!(key_t, TType::Never | TType::Error) && !(is_iter && first_unk && keywords.is_empty())
    {
        let kr = resolve_type(&key_t, &ctx.type_env);
        if is_possibly_none(&kr) { ctx.expr_error(call, "TY206", format!("Cannot compare possibly None '{}' in {name}()", format_type(&kr))); }
        else if matches!(kr, TType::Unknown) { ctx.expr_error(call, "TY204", format!("Cannot order elements of type '{}' in {name}()", format_type(&key_t))); }
        else
        {
            let ms = flatten_members(&kr);
            let ok = ms.iter().enumerate().all(|(i, a)| ms[i..].iter().all(|b| can_order_pair(a, b, &ctx.type_env)));
            if !ok { ctx.expr_error(call, "TY204", format!("Arguments to {name}() are not mutually comparable: '{}'", format_type(&kr))); }
        }
    }
    def_out.unwrap_or(res_t)
}

/// Check `map(fn, iter, ...)` with contextual lambda param inference from iterable element types.
pub(crate) fn check_map_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() < 2 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "map() requires a callable and iterable(s)"); return TType::Iterator(Box::new(TType::Unknown)); }
    let elems: Vec<TType> = args[1..].iter().map(|a| { let t = resolve_type(&check_expr(a, ctx, None), &ctx.type_env); if matches!(t, TType::Never | TType::Error) { t } else { iter_elem_type(&t, a, ctx) } }).collect();
    let exp_fn = TType::Func(FuncType { params: elems.iter().enumerate().map(|(i, e)| ParamType::with_kind(format!("p{i}"), e.clone(), false, ParamKind::PosOnly)).collect(), ret: Box::new(TType::Unknown), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() });
    let fn_t = resolve_type(&check_expr(&args[0], ctx, Some(&exp_fn)), &ctx.type_env);
    let callable = if let Some(f) = resolve_callable_ty(&fn_t, &ctx.type_env) { f } else { match fn_t
    {
        TType::Never | TType::Error => return TType::Iterator(Box::new(fn_t)),
        TType::Unknown => { ctx.expr_error(&args[0], "TY205", "Cannot pass 'unknown' callable to map()"); return TType::Iterator(Box::new(TType::Unknown)); }
        TType::Type(inner) => match resolve_type(&inner, &ctx.type_env)
        {
            TType::Class(c) =>
            {
                let ps = collect_class_members(&TType::Class(c.clone()), &ctx.type_env).1.get("__init__").map(|m| strip_self(m).params).unwrap_or_default();
                FuncType { params: ps, ret: Box::new(TType::Class(c.clone())), type_params: c.type_params, is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() }
            }
            _ => { ctx.expr_error(&args[0], "TY204", "map() first argument must be callable"); return TType::Iterator(Box::new(TType::Unknown)); }
        },
        _ => { ctx.expr_error(&args[0], "TY204", "map() first argument must be callable"); return TType::Iterator(Box::new(TType::Unknown)); }
    } };
    let (mut map, mut locked) = (HashMap::new(), HashSet::new());
    for (i, et) in elems.iter().enumerate()
    {
        if i == 0 { crate::analysis::expr::runtime_checks::check_hof_callable(&args[0], et, &args[1], "map", ctx); }
        if let Some(pt) = callable.params.get(i)
        {
            if !callable.type_params.is_empty() { unify_tv(&pt.ty, et, &mut map, &mut locked, false, &ctx.type_env); }
            let exp = substitute_type_vars(&pt.ty, &map);
            if !is_assignable(et, &exp, &ctx.type_env) { ctx.expr_error(&args[i + 1], "TY204", format!("map() arg '{}' incompatible with '{}'", format_type(et), format_type(&exp))); }
        }
    }
    TType::Iterator(Box::new(substitute_type_vars(&callable.ret, &map)))
}

/// Check `filter(pred, iter)` with contextual lambda param inference.
pub(crate) fn check_filter_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 2 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "filter() takes 2 positional arguments"); return TType::Iterator(Box::new(TType::Unknown)); }
    let t1 = resolve_type(&check_expr(&args[1], ctx, None), &ctx.type_env);
    let elem = if matches!(t1, TType::Never | TType::Error) { t1 } else { iter_elem_type(&t1, &args[1], ctx) };
    if !matches!(&args[0].kind, ExprKind::NoneLit)
    {
        let exp_fn = key_expected(&elem);
        let ft = resolve_type(&check_expr(&args[0], ctx, Some(&exp_fn)), &ctx.type_env);
        if matches!(ft, TType::Unknown) { ctx.expr_error(&args[0], "TY205", "Cannot pass 'unknown' callable to filter()"); }
        else if let Some(f) = resolve_callable_ty(&ft, &ctx.type_env) { if !f.any_params { if let Some(p0) = f.params.first() { if !is_assignable(&elem, &p0.ty, &ctx.type_env) { ctx.expr_error(&args[0], "TY204", "filter() predicate incompatible with element"); } } } }
        else if !matches!(ft, TType::Never | TType::Error | TType::Type(_)) { ctx.expr_error(&args[0], "TY204", "filter() first arg must be callable or None"); }
    }
    TType::Iterator(Box::new(elem))
}
