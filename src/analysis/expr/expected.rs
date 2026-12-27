//! Bidirectional expected-type extraction and unified default-value probing.

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::syntax::ast::Expr;
use crate::types::query::flatten_union;
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FuncType, TType};

/// Return `true` if `expected` directly or within a `Union` contains a `TType::Literal`.
pub(crate) fn expects_literal(expected: Option<&TType>, env: &TypeEnv) -> bool
{
    let Some(exp) = expected else { return false; };
    let res = resolve_type(exp, env);
    match res
    {
        TType::Literal(_) => true,
        TType::Union(ms) => ms.iter().any(|m| expects_literal(Some(m), env)),
        _ => false,
    }
}

/// Extract the element expected type for a `list`, `set`, `Sequence`, `Iterable`, or `Iterator`.
pub(crate) fn extract_seq_expected(expected: Option<&TType>, is_list: bool, is_set: bool, env: &TypeEnv) -> Option<TType>
{
    let exp = narrow_none(&resolve_type(expected?, env), false);
    for m in flatten_union(&exp)
    {
        let r = resolve_type(&m, env);
        match (is_list, is_set, r)
        {
            (true, false, TType::List(el) | TType::Sequence(el) | TType::Iterable(el)) => return Some(*el),
            (false, true, TType::Set(el)) => return Some(*el),
            (false, false, TType::Iterator(el) | TType::Iterable(el)) => return Some(*el),
            _ => {}
        }
    }
    None
}

/// Extract `(key_ty, val_ty)` expected types from a `Dict` or `Mapping` (including inside `Union`/`Optional`).
pub(crate) fn extract_dict_expected(expected: Option<&TType>, env: &TypeEnv) -> Option<(TType, TType)>
{
    let exp = narrow_none(&resolve_type(expected?, env), false);
    for m in flatten_union(&exp)
    {
        match resolve_type(&m, env)
        {
            TType::Dict(k, v) => return Some((*k, *v)),
            TType::Mapping(kv) => return Some((kv.0, kv.1)),
            _ => {}
        }
    }
    None
}

/// Extract a non-`any_params` callable expected signature from `expected` (including inside `Union`).
pub(crate) fn extract_callable_expected(expected: Option<&TType>, env: &TypeEnv) -> Option<FuncType>
{
    let exp = resolve_type(expected?, env);
    for m in flatten_union(&exp)
    {
        if let TType::Func(f) = resolve_type(&m, env)
        {
            if !f.any_params { return Some(f); }
        }
    }
    None
}

/// Wrap an expected result type in `Awaitable[expected]` for checking `await <expr>`.
pub(crate) fn extract_awaitable_expected(expected: Option<&TType>) -> Option<TType>
{
    expected.map(|e| TType::Awaitable(Box::new(e.clone())))
}

/// Check a fallback default expression (e.g., `dict.get`, `dict.pop`, `next`, `min`/`max`).
///
/// Probes against `primary_t` first, then `outer_expected`, before falling back to unchecked inference.
pub(crate) fn check_with_default(
    def_expr: &Expr, primary_t: &TType, outer_expected: Option<&TType>, ctx: &mut CheckContext,
) -> TType
{
    if ctx.probe(|probed, c| is_assignable(probed, primary_t, &c.type_env), |c| check_expr(def_expr, c, Some(primary_t))).is_some()
    {
        return primary_t.clone();
    }
    if let Some(exp) = outer_expected
    {
        if let Some(dt) = ctx.probe(|probed, c| is_assignable(probed, exp, &c.type_env), |c| check_expr(def_expr, c, Some(exp)))
        {
            return make_union(vec![primary_t.clone(), dt]);
        }
    }
    let dt = check_expr(def_expr, ctx, None);
    make_union(vec![primary_t.clone(), dt])
}
