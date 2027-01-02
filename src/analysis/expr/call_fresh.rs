//! Fresh inline container literal helpers for generic call inference (`#130`).

use std::collections::{HashMap, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_extra::unify_tv;
use crate::analysis::expr::check::check_expr;
use crate::analysis::type_subst::substitute_type_vars;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{FuncType, TType};

/// Return `true` if `expr` is a freshly written inline container literal or lambda deferred for generic inference.
pub(super) fn is_fresh_container_lit(expr: &Expr) -> bool
{
    matches!(expr.kind, ExprKind::List(_) | ExprKind::Set(_) | ExprKind::Dict(_) | ExprKind::Lambda { .. })
}

/// Propagate outer generic `type_params` / `tp_bounds` not yet bound in `map` onto a returned `FuncType` (`#301`).
pub(super) fn propagate_unbound_tps(ret: TType, fn_t: &FuncType, map: &HashMap<String, TType>) -> TType
{
    let TType::Func(mut rf) = ret else { return ret; };
    let mut free = Vec::new();
    for p in &rf.params { crate::types::subst::collect_type_vars(&p.ty, &mut free); }
    crate::types::subst::collect_type_vars(&rf.ret, &mut free);
    for tp in &fn_t.type_params
    {
        if !map.contains_key(tp) && free.contains(tp) && !rf.type_params.contains(tp)
        {
            rf.type_params.push(tp.clone());
            for b in &fn_t.tp_bounds { if b.0 == *tp && !rf.tp_bounds.iter().any(|x| x.0 == b.0) { rf.tp_bounds.push(b.clone()); } }
        }
    }
    TType::Func(rf)
}

/// Check assignability allowing covariance on the outermost fresh container literal (`#130`).
pub(super) fn fresh_lit_assignable(arg_t: &TType, exp_t: &TType, env: &TypeEnv) -> bool
{
    let a = resolve_type(arg_t, env);
    let e = resolve_type(exp_t, env);
    match (&a, &e)
    {
        (TType::List(ae), TType::List(ee)) | (TType::Set(ae), TType::Set(ee)) =>
            matches!(ae.as_ref(), TType::Never) || is_assignable(ae, ee, env),
        (TType::Dict(ak, av), TType::Dict(ek, ev)) =>
            (matches!(ak.as_ref(), TType::Never) && matches!(av.as_ref(), TType::Never))
            || (is_assignable(ak, ek, env) && is_assignable(av, ev, env)),
        (TType::TypedDict(td), TType::Dict(ek, ev)) =>
            is_assignable(&TType::str(), ek, env) && td.fields.iter().all(|f| is_assignable(&f.ty, ev, env)),
        _ => is_assignable(&a, &e, env),
    }
}

/// Unify a fresh container literal against `param_t` without locking invariant type variables (`#130`).
pub(super) fn unify_fresh_lit(
    param_t: &TType, arg_t: &TType, map: &mut HashMap<String, TType>, env: &TypeEnv,
)
{
    let mut tmp_locked = HashSet::new();
    match (param_t, arg_t)
    {
        (TType::List(pe), TType::List(ae)) | (TType::Set(pe), TType::Set(ae)) =>
            unify_tv(pe, ae, map, &mut tmp_locked, false, env),
        (TType::Dict(pk, pv), TType::Dict(ak, av)) =>
        {
            unify_tv(pk, ak, map, &mut tmp_locked, false, env);
            unify_tv(pv, av, map, &mut tmp_locked, false, env);
        }
        (TType::Dict(pk, pv), TType::TypedDict(td)) =>
        {
            unify_tv(pk, &TType::str(), map, &mut tmp_locked, false, env);
            for f in &td.fields { unify_tv(pv, &f.ty, map, &mut tmp_locked, false, env); }
        }
        _ => unify_tv(param_t, arg_t, map, &mut tmp_locked, false, env),
    }
}

/// Check deferred fresh container literals after non-literal args have bound type vars (`#130`).
pub(super) fn check_fresh_literals<'a>(
    fresh: Vec<(&'a Expr, TType)>,
    map: &mut HashMap<String, TType>,
    deferred: &mut Vec<(&'a Expr, TType, TType, bool)>,
    ctx: &mut CheckContext,
)
{
    for (arg, param_t) in fresh
    {
        let exp = if map.is_empty() { param_t.clone() } else { substitute_type_vars(&param_t, map) };
        let arg_t = check_expr(arg, ctx, Some(&exp));
        if matches!(arg.kind, ExprKind::Lambda { .. }) { let mut lk = HashSet::new(); unify_tv(&param_t, &arg_t, map, &mut lk, false, &ctx.type_env); deferred.push((arg, arg_t, param_t, false)); }
        else { unify_fresh_lit(&param_t, &arg_t, map, &ctx.type_env); deferred.push((arg, arg_t, param_t, true)); }
    }
}

/// Validate deferred generic call arguments, allowing covariance only for fresh literals (`#130`).
pub(super) fn finish_deferred(
    deferred: Vec<(&Expr, TType, TType, bool)>,
    map: &HashMap<String, TType>,
    ctx: &mut CheckContext,
)
{
    for (node, arg_t, param_t, is_fresh) in deferred
    {
        let exp = if map.is_empty() { param_t } else { substitute_type_vars(&param_t, map) };
        let ok = if is_fresh { fresh_lit_assignable(&arg_t, &exp, &ctx.type_env) }
        else { is_assignable(&arg_t, &exp, &ctx.type_env) };
        if !ok
        {
            ctx.expr_error(node, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(&arg_t), format_type(&exp)));
        }
    }
}
