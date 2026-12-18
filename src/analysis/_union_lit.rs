//! Union-targeted dictionary literal checking helpers for Tython.

use crate::analysis::check_ctx::CheckContext;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{TType, TypedDictShape};

fn iter_union_members(ty: &TType, env: &crate::types::subtyping::TypeEnv, out: &mut Vec<TType>)
{
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = res
    {
        for m in ms { iter_union_members(&m, env, out); }
    }
    else { out.push(res); }
}

fn probe_with<F>(ctx: &mut CheckContext, f: F) -> Option<TType>
where
    F: FnOnce(&mut CheckContext) -> TType,
{
    let prev_diags = std::mem::take(&mut ctx.diagnostics);
    let prev_expr_types = std::mem::take(&mut ctx.expr_types);
    let res = f(ctx);
    if ctx.diagnostics.is_empty()
    {
        ctx.diagnostics = prev_diags;
        let new_expr_types = std::mem::replace(&mut ctx.expr_types, prev_expr_types);
        ctx.expr_types.extend(new_expr_types);
        return Some(res);
    }
    ctx.diagnostics = prev_diags;
    ctx.expr_types = prev_expr_types;
    None
}

/// Try checking a dict literal against `TypedDictShape` or `Dict` members of a union.
pub(crate) fn check_dict_against_union<FS, FD>(
    union_members: &[TType],
    ctx: &mut CheckContext,
    mut check_shape: FS,
    mut check_dict: FD,
) -> Option<TType>
where
    FS: FnMut(&TypedDictShape, &mut CheckContext) -> TType,
    FD: FnMut(&TType, &TType, &mut CheckContext) -> TType,
{
    let mut members = Vec::new();
    for m in union_members { iter_union_members(m, &ctx.type_env, &mut members); }

    let shapes: Vec<TypedDictShape> = members.iter().filter_map(|m| match m
    {
        TType::TypedDict(s) => Some(s.clone()),
        _ => None,
    }).collect();
    let dicts: Vec<(TType, TType)> = members.iter().filter_map(|m| match m
    {
        TType::Dict(k, v) => Some(((**k).clone(), (**v).clone())),
        _ => None,
    }).collect();

    if shapes.is_empty() && dicts.is_empty() { return None; }

    for shape in &shapes
    {
        if let Some(res) = probe_with(ctx, |c| check_shape(shape, c)) { return Some(res); }
    }
    for (dk, dv) in &dicts
    {
        if let Some(res) = probe_with(ctx, |c| check_dict(dk, dv, c)) { return Some(res); }
    }
    None
}
