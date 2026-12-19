//! Union-targeted dictionary literal and dict-unpacking helpers for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, TType, TypedDictShape};

fn iter_union_members(ty: &TType, env: &crate::types::subtyping::TypeEnv, seen: &mut BTreeSet<String>, out: &mut Vec<TType>)
{
    if let TType::TypeRef(r) = ty { if !seen.insert(r.clone()) { return; } }
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = res
    {
        for m in ms { iter_union_members(&m, env, seen, out); }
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
    let mut seen = BTreeSet::new();
    for m in union_members { iter_union_members(m, &ctx.type_env, &mut seen, &mut members); }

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

/// Check a `**spread` entry in a dictionary literal and return `(key_ty, val_ty)`.
pub(crate) fn unpack_dict_entry(spread: &crate::syntax::ast::Expr, ctx: &mut CheckContext) -> (TType, TType)
{
    let raw = check_expr(spread, ctx, None);
    let res = resolve_type(&raw, &ctx.type_env);
    match res
    {
        TType::Never => (TType::Never, TType::Never),
        TType::Unknown => (TType::Unknown, TType::Unknown),
        TType::Dict(k, v) => (*k, *v),
        TType::TypedDict(shape) =>
        {
            let v = if shape.fields.is_empty() { TType::Never }
            else { make_union(shape.fields.into_iter().map(|f| f.ty).collect()) };
            (TType::str(), v)
        }
        other =>
        {
            ctx.expr_error(spread, "TY204", format!("Dict unpacking target must be a mapping, got '{}'", format_type(&other)));
            (TType::Never, TType::Never)
        }
    }
}

/// Check a dictionary literal against a `TypedDictShape` target (`TY204` / `TY209`).
pub(crate) fn check_typed_dict_lit(
    entries: &[(Option<Expr>, Expr)],
    shape: &TypedDictShape,
    expr: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut seen: HashSet<String> = HashSet::new();
    for (k_opt, v) in entries
    {
        let Some(k) = k_opt else
        {
            check_expr(v, ctx, None);
            ctx.expr_error(expr, "TY204", "TypedDict keys must be string literals");
            continue;
        };
        let ExprKind::Str(key) = &k.kind else
        {
            check_expr(k, ctx, None); check_expr(v, ctx, None);
            ctx.expr_error(expr, "TY204", "TypedDict keys must be string literals");
            continue;
        };
        ctx.expr_types.insert(k.id, TType::str());
        seen.insert(key.clone());
        let Some(spec) = f_map.get(key.as_str()) else
        {
            check_expr(v, ctx, None);
            ctx.expr_error(k, "TY209", format!("Excess property '{key}' not in {}", shape.name.as_deref().unwrap_or("dict shape")));
            continue;
        };
        let vt = check_expr(v, ctx, Some(&spec.ty));
        if !is_assignable(&vt, &spec.ty, &ctx.type_env)
        {
            ctx.expr_error(v, "TY204", format!("Field '{key}' expects '{}', got '{}'", format_type(&spec.ty), format_type(&vt)));
        }
    }
    for f in &shape.fields
    {
        if f.required && !seen.contains(&f.name) { ctx.expr_error(expr, "TY204", format!("Missing required key '{}'", f.name)); }
    }
    TType::TypedDict(shape.clone())
}
