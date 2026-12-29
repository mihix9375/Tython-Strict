//! Unified nested type walkers, iterator eagerness, dict alias, and expression exposure helpers.

use std::collections::HashSet;

use crate::analysis::effects::invalidate::EffectEnv;
use crate::syntax::ast::{Expr, ExprKind, SubscriptSlice};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

/// Visit every nested nominal (`Class`/`Interface`) type reachable inside `ty` up to `depth <= 16`.
/// Stops early and returns `true` when `f` returns `true`.
pub(crate) fn visit_nested_nominal(
    ty: &TType,
    env: &TypeEnv,
    depth: usize,
    f: &mut impl FnMut(&TType) -> bool,
) -> bool
{
    if depth > 16 { return false; }
    let res = resolve_type(ty, env);
    match &res
    {
        TType::Class(_) | TType::Interface(_) => f(&res),
        TType::Union(ms) => ms.iter().any(|m| visit_nested_nominal(m, env, depth + 1, f)),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e)
        | TType::Iterable(e) | TType::Iterator(e) => visit_nested_nominal(e, env, depth + 1, f),
        TType::Tuple { elems, .. } => elems.iter().any(|e| visit_nested_nominal(e, env, depth + 1, f)),
        TType::Dict(k, v) => visit_nested_nominal(k, env, depth + 1, f) || visit_nested_nominal(v, env, depth + 1, f),
        TType::Mapping(kv) => visit_nested_nominal(&kv.0, env, depth + 1, f) || visit_nested_nominal(&kv.1, env, depth + 1, f),
        TType::TypedDict(s) => s.fields.iter().any(|fld| visit_nested_nominal(&fld.ty, env, depth + 1, f)),
        TType::TypeVar { bound: Some(b), .. } => visit_nested_nominal(b, env, depth + 1, f),
        _ => false,
    }
}

/// Unwrap unshadowed built-in iterator wrappers (`reversed`, `enumerate`, `zip`, `iter`).
pub(crate) fn unwrap_iter_wrappers<'a>(a: &'a Expr, env: &EffectEnv<'_>) -> Vec<&'a Expr>
{
    if let ExprKind::Call { func, args, keywords } = &a.kind
    {
        if keywords.is_empty() && matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "reversed" | "enumerate" | "zip" | "iter") && env.scopes.lookup(env.scope, n).is_none())
        {
            return args.iter().flat_map(|ia| unwrap_iter_wrappers(ia, env)).collect();
        }
    }
    vec![a]
}

fn is_eager_type(t: &TType, env: &TypeEnv) -> bool
{
    match resolve_type(t, env)
    {
        TType::List(_) | TType::Tuple { .. } | TType::Set(_) | TType::Dict(_, _) | TType::TypedDict(_)
        | TType::Range | TType::DictView(_) | TType::Literal(_) | TType::Never
        | TType::Primitive(Primitive::Str | Primitive::Bytes | Primitive::Int | Primitive::Float | Primitive::Bool | Primitive::None) => true,
        TType::Union(ms) => ms.iter().all(|m| is_eager_type(m, env)),
        _ => false,
    }
}

/// Return `true` when `a` is an eager concrete container or built-in wrapper over eager containers.
pub(crate) fn is_eager_builtin_iter_arg(a: &Expr, env: &EffectEnv<'_>) -> bool
{
    unwrap_iter_wrappers(a, env).into_iter().all(|leaf| env.expr_types.get(&leaf.id).is_some_and(|t| is_eager_type(t, env.type_env)))
}

/// Return `true` if `ty` may hold a callable value or class constructor reaching global writers.
pub(crate) fn type_may_hold_callable(ty: &TType, has_cls_gl: bool, env: &TypeEnv, seen: &mut HashSet<String>) -> bool
{
    match resolve_type(ty, env)
    {
        TType::Func(_) | TType::Unknown => true,
        TType::Class(c) => has_cls_gl && seen.insert(c.name),
        TType::Interface(_) => has_cls_gl,
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::DictView(e) => type_may_hold_callable(&e, has_cls_gl, env, seen),
        TType::Dict(k, v) => type_may_hold_callable(&k, has_cls_gl, env, seen) || type_may_hold_callable(&v, has_cls_gl, env, seen),
        TType::Mapping(kv) => type_may_hold_callable(&kv.0, has_cls_gl, env, seen) || type_may_hold_callable(&kv.1, has_cls_gl, env, seen),
        TType::Tuple { elems, .. } | TType::Union(elems) => elems.iter().any(|e| type_may_hold_callable(e, has_cls_gl, env, seen)),
        TType::TypedDict(s) => s.fields.iter().any(|f| type_may_hold_callable(&f.ty, has_cls_gl, env, seen)),
        _ => false,
    }
}

fn types_may_overlap(a: &TType, b: &TType, env: &TypeEnv) -> bool
{
    let (ar, br) = (resolve_type(a, env), resolve_type(b, env));
    if matches!(ar, TType::Unknown | TType::Never | TType::TypeVar { .. })
        || matches!(br, TType::Unknown | TType::Never | TType::TypeVar { .. }) { return true; }
    if let TType::Union(ms) = &ar { return ms.iter().any(|m| types_may_overlap(m, &br, env)); }
    if let TType::Union(ms) = &br { return ms.iter().any(|m| types_may_overlap(&ar, m, env)); }
    is_assignable(&ar, &br, env) || is_assignable(&br, &ar, env)
}

/// Return `true` if two dict-like types can possibly refer to the same runtime object.
pub(crate) fn dict_types_may_alias(e_ty: &TType, d_ty: &TType, env: &TypeEnv) -> bool
{
    let (er, dr) = (resolve_type(e_ty, env), resolve_type(d_ty, env));
    if matches!(er, TType::Unknown | TType::Never | TType::TypeVar { .. } | TType::Mapping(_) | TType::Class(_) | TType::Interface(_))
        || matches!(dr, TType::Unknown | TType::Never | TType::TypeVar { .. } | TType::Mapping(_) | TType::Class(_) | TType::Interface(_)) { return true; }
    if let TType::Union(ms) = &er { return ms.iter().any(|m| dict_types_may_alias(m, &dr, env)); }
    if let TType::Union(ms) = &dr { return ms.iter().any(|m| dict_types_may_alias(&er, m, env)); }
    match (&er, &dr)
    {
        (TType::Dict(ek, ev), TType::Dict(dk, dv)) => types_may_overlap(ek, dk, env) && types_may_overlap(ev, dv, env),
        (TType::Dict(ek, ev), TType::TypedDict(s)) | (TType::TypedDict(s), TType::Dict(ek, ev)) =>
            types_may_overlap(ek, &TType::str(), env) && (s.fields.is_empty() || s.fields.iter().any(|f| types_may_overlap(ev, &f.ty, env))),
        (TType::TypedDict(_), TType::TypedDict(_)) => true,
        _ => false,
    }
}

/// Return `true` if `expr` directly exposes `name` (not merely indexing `name[k]`).
pub(crate) fn expr_exposes_name(expr: &Expr, name: &str) -> bool
{
    match &expr.kind
    {
        ExprKind::Name(n) => n == name,
        ExprKind::Subscript { value, slice } =>
        {
            let idx_hit = match slice.as_ref()
            {
                SubscriptSlice::Index(i) => expr_exposes_name(i, name),
                SubscriptSlice::Slice { lower, upper, step } => [lower, upper, step].into_iter().flatten().any(|p| expr_exposes_name(p, name)),
            };
            idx_hit || (!matches!(&value.kind, ExprKind::Name(n) if n == name) && expr_exposes_name(value, name))
        }
        ExprKind::Tuple(es) | ExprKind::List(es) | ExprKind::Set(es) | ExprKind::BoolOp { values: es, .. } => es.iter().any(|e| expr_exposes_name(e, name)),
        ExprKind::Dict(es) => es.iter().any(|(k, v)| k.as_ref().is_some_and(|ke| expr_exposes_name(ke, name)) || expr_exposes_name(v, name)),
        ExprKind::Starred(i) | ExprKind::NamedExpr { value: i, .. } => expr_exposes_name(i, name),
        ExprKind::IfExp { body, orelse, .. } => expr_exposes_name(body, name) || expr_exposes_name(orelse, name),
        _ => false,
    }
}

/// Return `true` if mutating dict expression `e_expr: e_ty` may alias narrowed dict `dname`.
pub(crate) fn dict_var_may_alias(e_ty: &TType, e_expr: &Expr, dname: &str, env: &EffectEnv<'_>) -> bool
{
    if expr_exposes_name(e_expr, dname) { return true; }
    let Some(d_ty) = env.lookup_var(dname) else { return true; };
    dict_types_may_alias(e_ty, &d_ty, env.type_env)
}
