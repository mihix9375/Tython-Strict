//! Argument-to-parameter matching (`ParamKind`, `*args`/`**kwargs`, unpacking, 2-pass generics).

use std::collections::{HashMap, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::call_extra::unify_tv;
use crate::analysis::expr::call_fresh::{check_fresh_literals, finish_deferred, is_fresh_container_lit};
use crate::analysis::expr::calls::check_typed_val;
use crate::analysis::expr::check::check_expr;
use crate::analysis::type_subst::substitute_type_vars;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{FuncType, ParamKind, TType};

pub(crate) fn check_func_args(fn_t: &FuncType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if !fn_t.overloads.is_empty() { return crate::analysis::expr::call_overload::check_overloaded_call(fn_t, call, args, keywords, ctx); }
    check_func_args_single(fn_t, call, args, keywords, ctx)
}

/// Check `args` and `keywords` against a single non-overloaded `FuncType`.
pub(crate) fn check_func_args_single(
    fn_t: &FuncType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    let wrap = |r: TType| if fn_t.is_async { TType::Awaitable(Box::new(r)) } else { r };
    if let Some(ref ps) = fn_t.param_spec
    {
        if crate::analysis::expr::call_overload::is_ps_forward(fn_t, args, keywords, ctx) { return crate::analysis::expr::call_overload::check_ps_forward(fn_t, args, keywords, ctx); }
        let lead = fn_t.params.len();
        for (i, a) in args.iter().enumerate() { match &a.kind { ExprKind::Starred(in_e) => check_expr(in_e, ctx, None), _ => check_expr(a, ctx, (i < lead).then(|| &fn_t.params[i].ty)) }; }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        ctx.expr_error(call, "TY204", format!("Call to ParamSpec callable requires forwarding '*{ps}.args, **{ps}.kwargs'"));
        return wrap((*fn_t.ret).clone());
    }
    if fn_t.any_params { for a in args { match &a.kind { ExprKind::Starred(i) => check_expr(i, ctx, None), _ => check_expr(a, ctx, None) }; } for (_, kv) in keywords { check_expr(kv, ctx, None); } return wrap((*fn_t.ret).clone()); }
    let (mut pos_slots, mut kw_map, mut pos_only) = (Vec::new(), HashMap::new(), HashSet::new());
    let (mut va_idx, mut kw_idx) = (None, None);
    for (i, p) in fn_t.params.iter().enumerate()
    {
        if p.kind == ParamKind::VarArgs { va_idx = Some(i); } else if p.kind == ParamKind::KwArgs { kw_idx = Some(i); }
        else { if p.kind == ParamKind::PosOnly { pos_slots.push(i); pos_only.insert(p.name.as_str()); } else if p.kind == ParamKind::PosOrKw { pos_slots.push(i); kw_map.insert(p.name.as_str(), i); } else { kw_map.insert(p.name.as_str(), i); } }
    }

    let named_kw: HashSet<usize> = keywords.iter().filter_map(|(k, _)| k.as_deref().and_then(|n| kw_map.get(n).copied())).collect();
    let (mut map, mut locked, has_tv) = (HashMap::new(), HashSet::new(), !fn_t.type_params.is_empty());
    let (mut bound, mut pos_cur, mut unpacked_pos) = (HashSet::new(), 0usize, false);
    let mut deferred: Vec<(&Expr, TType, TType, bool)> = Vec::new();
    let mut fresh: Vec<(&Expr, TType)> = Vec::new();
    for arg in args
    {
        if let ExprKind::Starred(inner) = &arg.kind
        {
            let it = resolve_type(&check_expr(inner, ctx, None), &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &it
            {
                for et in elems
                {
                    if let Some(&idx) = pos_slots.get(pos_cur) { pos_cur += 1; bound.insert(idx); record_arg(inner, et, &fn_t.params[idx].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
                    else if let Some(va) = va_idx { bound.insert(va); record_arg(inner, et, &fn_t.params[va].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
                    else { ctx.expr_error(arg, "TY204", "Too many positional arguments"); }
                }
                continue;
            }
            unpacked_pos = true;
            if matches!(it, TType::Never) { continue; }
            let elem_t = iter_elem_type(&it, inner, ctx);
            if pos_cur >= pos_slots.len() && va_idx.is_none() { ctx.expr_error(arg, "TY204", "Too many positional arguments"); }
            else { for &idx in &pos_slots[pos_cur..] { if !named_kw.contains(&idx) { record_arg(inner, &elem_t, &fn_t.params[idx].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); } } if let Some(va) = va_idx { bound.insert(va); record_arg(inner, &elem_t, &fn_t.params[va].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); } }
            continue;
        }
        if !unpacked_pos && pos_cur < pos_slots.len()
        {
            let idx = pos_slots[pos_cur]; pos_cur += 1; bound.insert(idx);
            if has_tv && is_fresh_container_lit(arg) { fresh.push((arg, fn_t.params[idx].ty.clone())); }
            else { check_single_arg(arg, &fn_t.params[idx].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
        }
        else if let Some(va) = va_idx { bound.insert(va); check_single_arg(arg, &fn_t.params[va].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
        else { check_expr(arg, ctx, None); ctx.expr_error(arg, "TY204", format!("Expected at most {} positional args", pos_slots.len())); }
    }

    let mut unpacked_kw = false;
    for (kw_name, kw_val) in keywords
    {
        let Some(k) = kw_name.as_deref() else
        {
            if check_kw_unpack(kw_val, fn_t, &kw_map, kw_idx, &mut bound, &mut map, &mut locked, has_tv, &mut deferred, ctx) { unpacked_kw = true; }
            continue;
        };
        if pos_only.contains(k) { if let Some(pi) = fn_t.params.iter().position(|p| p.name == k) { bound.insert(pi); } check_expr(kw_val, ctx, None); ctx.expr_error(kw_val, "TY204", format!("Positional-only parameter '{k}' cannot be passed as keyword")); continue; }
        if let Some(&idx) = kw_map.get(k)
        {
            if !bound.insert(idx) { ctx.expr_error(kw_val, "TY204", format!("Multiple values for argument '{k}'")); }
            if has_tv && is_fresh_container_lit(kw_val) { fresh.push((kw_val, fn_t.params[idx].ty.clone())); }
            else { check_single_arg(kw_val, &fn_t.params[idx].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
        }
        else if let Some(kwi) = kw_idx { bound.insert(kwi); check_single_arg(kw_val, &fn_t.params[kwi].ty, ctx, &mut map, &mut locked, has_tv, &mut deferred); }
        else { check_expr(kw_val, ctx, None); ctx.expr_error(kw_val, "TY204", format!("Unexpected keyword argument '{k}'")); }
    }

    let ret = if has_tv
    {
        let ps_map = crate::analysis::expr::call_overload::collect_ps_map(&deferred, &ctx.type_env);
        check_fresh_literals(fresh, &mut map, &mut deferred, ctx);
        crate::analysis::expr::call_overload::check_tp_bounds(&fn_t.tp_bounds, &mut map, call.span, ctx);
        finish_deferred(deferred, &map, ctx);
        crate::analysis::constraints::check_orderable_tps(fn_t, &map, call, ctx);
        crate::analysis::expr::call_fresh::propagate_unbound_tps(crate::analysis::expr::call_overload::subst_tv_and_ps(&fn_t.ret, &map, &ps_map), fn_t, &map)
    }
    else if map.is_empty() { (*fn_t.ret).clone() } else { substitute_type_vars(&fn_t.ret, &map) };
    for (idx, p) in fn_t.params.iter().enumerate()
    {
        if bound.contains(&idx) || p.has_default || matches!(p.kind, ParamKind::VarArgs | ParamKind::KwArgs) { continue; }
        if (unpacked_pos && matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)) || (unpacked_kw && matches!(p.kind, ParamKind::PosOrKw | ParamKind::KwOnly)) { continue; }
        ctx.expr_error(call, "TY204", format!("Missing required argument '{}'", p.name));
    }
    wrap(ret)
}

#[allow(clippy::too_many_arguments)]
fn check_kw_unpack<'a>(
    kw_val: &'a Expr, fn_t: &FuncType, kw_map: &HashMap<&str, usize>, kw_idx: Option<usize>,
    bound: &mut HashSet<usize>, map: &mut HashMap<String, TType>, locked: &mut HashSet<String>,
    has_tv: bool, deferred: &mut Vec<(&'a Expr, TType, TType, bool)>, ctx: &mut CheckContext,
) -> bool
{
    let dt = resolve_type(&check_expr(kw_val, ctx, None), &ctx.type_env);
    match &dt
    {
        TType::Never => true,
        TType::Unknown => { ctx.expr_error(kw_val, "TY205", "Cannot unpack 'unknown' into keyword arguments"); true }
        TType::Dict(dk, dv) =>
        {
            if !is_assignable(dk, &TType::str(), &ctx.type_env) { ctx.expr_error(kw_val, "TY204", "**kwargs keys must be str"); }
            if let Some(kwi) = kw_idx { record_arg(kw_val, dv, &fn_t.params[kwi].ty, ctx, map, locked, has_tv, deferred); }
            for (i, p) in fn_t.params.iter().enumerate()
            {
                if !bound.contains(&i) && !p.has_default && matches!(p.kind, ParamKind::PosOrKw | ParamKind::KwOnly)
                {
                    record_arg(kw_val, dv, &p.ty, ctx, map, locked, has_tv, deferred);
                }
            }
            true
        }
        TType::TypedDict(shape) =>
        {
            for f in &shape.fields
            {
                if let Some(&idx) = kw_map.get(f.name.as_str())
                {
                    if f.required && !bound.insert(idx) { ctx.expr_error(kw_val, "TY204", format!("Multiple values for '{}'", f.name)); }
                    record_arg(kw_val, &f.ty, &fn_t.params[idx].ty, ctx, map, locked, has_tv, deferred);
                }
                else if let Some(kwi) = kw_idx { record_arg(kw_val, &f.ty, &fn_t.params[kwi].ty, ctx, map, locked, has_tv, deferred); }
                else { ctx.expr_error(kw_val, "TY204", format!("Unexpected keyword '{}' in **kwargs", f.name)); }
            }
            false
        }
        _ => { ctx.expr_error(kw_val, "TY204", format!("**kwargs requires dict, got '{}'", format_type(&dt))); false }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_arg<'a>(
    node: &'a Expr, arg_t: &TType, param_t: &TType, ctx: &mut CheckContext,
    map: &mut HashMap<String, TType>, locked: &mut HashSet<String>, has_tv: bool,
    deferred: &mut Vec<(&'a Expr, TType, TType, bool)>,
)
{
    if has_tv
    {
        unify_tv(param_t, arg_t, map, locked, false, &ctx.type_env);
        deferred.push((node, arg_t.clone(), param_t.clone(), false));
    }
    else { check_typed_val(node, arg_t, param_t, ctx, map, false); }
}

#[allow(clippy::too_many_arguments)]
fn check_single_arg<'a>(
    arg: &'a Expr, param_t: &TType, ctx: &mut CheckContext,
    map: &mut HashMap<String, TType>, locked: &mut HashSet<String>, infer_tv: bool,
    deferred: &mut Vec<(&'a Expr, TType, TType, bool)>,
)
{
    let exp = if map.is_empty() { param_t.clone() } else { substitute_type_vars(param_t, map) };
    let arg_t = check_expr(arg, ctx, Some(&exp));
    record_arg(arg, &arg_t, param_t, ctx, map, locked, infer_tv, deferred);
}
