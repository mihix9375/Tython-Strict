//! Container literal checking (lists, sets, tuples, dicts) for Tython.

use std::collections::{HashMap, HashSet};

use crate::analysis::_union_lit::check_dict_against_union;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, narrow_none, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, TType, TypedDictShape};

/// Sequence literal kind.
pub(crate) enum SeqKind
{
    List, Set, Tuple,
}

/// Check list, set, and tuple literal expressions.
pub(crate) fn check_seq(
    kind: SeqKind,
    elts: &[Expr],
    expr: &Expr,
    ctx: &mut CheckContext,
    expected: Option<&TType>,
) -> TType
{
    let res_exp = expected.map(|e| narrow_none(&resolve_type(e, &ctx.type_env), false));
    if matches!(kind, SeqKind::Tuple)
    {
        if let Some(TType::Tuple { elems: exp_elems, variadic: false }) = &res_exp
        {
            if exp_elems.len() == elts.len()
            {
                let out: Vec<TType> = elts.iter().zip(exp_elems.iter()).map(|(e, et)| check_expr(e, ctx, Some(et))).collect();
                return TType::Tuple { elems: out, variadic: false };
            }
        }
        let el_exp = match &res_exp
        {
            Some(TType::Tuple { elems, variadic: true }) => elems.first().cloned(),
            _ => None,
        };
        let out: Vec<TType> = elts.iter().map(|e| check_expr(e, ctx, el_exp.as_ref())).collect();
        return TType::Tuple { elems: out, variadic: false };
    }
    let is_list = matches!(kind, SeqKind::List);
    if elts.is_empty()
    {
        let ok = if is_list { matches!(res_exp, Some(TType::List(_))) } else { matches!(res_exp, Some(TType::Set(_))) };
        if !ok
        {
            let label = if is_list { "list" } else { "set" };
            ctx.expr_error(expr, "TY201", format!("Empty {label} literal requires a type annotation"));
        }
        return if is_list { TType::List(Box::new(TType::Never)) } else { TType::Set(Box::new(TType::Never)) };
    }
    let elem_exp = match (&res_exp, is_list)
    {
        (Some(TType::List(el)), true) | (Some(TType::Set(el)), false) => Some((**el).clone()),
        _ => None,
    };
    let elt_types: Vec<TType> = elts.iter().map(|e| check_expr(e, ctx, elem_exp.as_ref())).collect();
    if let Some(ref ee) = elem_exp
    {
        if elt_types.iter().all(|et| is_assignable(et, ee, &ctx.type_env))
        {
            return if is_list { TType::List(Box::new(ee.clone())) } else { TType::Set(Box::new(ee.clone())) };
        }
    }
    let u = make_union(elt_types);
    if is_list { TType::List(Box::new(u)) } else { TType::Set(Box::new(u)) }
}

/// Check dict literals against `Dict`, `TypedDictShape`, or infer structural shape.
pub(crate) fn check_dict_lit(
    entries: &[(Option<Expr>, Expr)],
    expr: &Expr,
    ctx: &mut CheckContext,
    expected: Option<&TType>,
) -> TType
{
    let res_exp = expected.map(|e| narrow_none(&resolve_type(e, &ctx.type_env), false));
    match &res_exp
    {
        Some(TType::TypedDict(shape)) => return check_typed_dict_lit(entries, shape, expr, ctx),
        Some(TType::Dict(dk, dv)) => return check_homogeneous_dict_lit(entries, dk, dv, ctx),
        Some(TType::Union(ms)) =>
        {
            if let Some(matched) = check_dict_against_union(
                ms, ctx,
                |shape, c| check_typed_dict_lit(entries, shape, expr, c),
                |dk, dv, c| check_homogeneous_dict_lit(entries, dk, dv, c),
            )
            {
                return matched;
            }
        }
        _ => {}
    }
    if entries.is_empty()
    {
        ctx.expr_error(expr, "TY201", "Empty dict literal requires a type annotation");
        return TType::Dict(Box::new(TType::Never), Box::new(TType::Never));
    }
    if entries.iter().all(|(k, _)| matches!(k, Some(Expr { kind: ExprKind::Str(_), .. })))
    {
        let mut fields = Vec::with_capacity(entries.len());
        for (k_opt, v) in entries
        {
            let Some(k) = k_opt else { continue; };
            let ExprKind::Str(key_s) = &k.kind else { continue; };
            ctx.expr_types.insert(k.id, TType::str());
            let vt = check_expr(v, ctx, None);
            fields.push(FieldSpec::new(key_s.clone(), vt, true, false));
        }
        return TType::TypedDict(TypedDictShape { name: None, fields });
    }
    let kts: Vec<TType> = entries.iter().filter_map(|(k, _)| k.as_ref().map(|ke| check_expr(ke, ctx, None))).collect();
    let vts: Vec<TType> = entries.iter().map(|(_, v)| check_expr(v, ctx, None)).collect();
    TType::Dict(Box::new(make_union(kts)), Box::new(make_union(vts)))
}

fn check_homogeneous_dict_lit(
    entries: &[(Option<Expr>, Expr)],
    dk: &TType,
    dv: &TType,
    ctx: &mut CheckContext,
) -> TType
{
    let kt: Vec<TType> = entries.iter().filter_map(|(k, _)| k.as_ref().map(|ke| check_expr(ke, ctx, Some(dk)))).collect();
    let vt: Vec<TType> = entries.iter().map(|(_, v)| check_expr(v, ctx, Some(dv))).collect();
    if entries.is_empty() { return TType::Dict(Box::new(TType::Never), Box::new(TType::Never)); }
    if kt.iter().all(|k| is_assignable(k, dk, &ctx.type_env)) && vt.iter().all(|v| is_assignable(v, dv, &ctx.type_env))
    {
        return TType::Dict(Box::new(dk.clone()), Box::new(dv.clone()));
    }
    TType::Dict(Box::new(make_union(kt)), Box::new(make_union(vt)))
}

fn check_typed_dict_lit(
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
            check_expr(k, ctx, None);
            check_expr(v, ctx, None);
            ctx.expr_error(expr, "TY204", "TypedDict keys must be string literals");
            continue;
        };
        ctx.expr_types.insert(k.id, TType::str());
        seen.insert(key.clone());
        let Some(spec) = f_map.get(key.as_str()) else
        {
            check_expr(v, ctx, None);
            let label = shape.name.as_deref().unwrap_or("dict shape");
            ctx.expr_error(k, "TY209", format!("Excess property '{key}' not in {label}"));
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
        if f.required && !seen.contains(&f.name)
        {
            ctx.expr_error(expr, "TY204", format!("Missing required key '{}'", f.name));
        }
    }
    TType::TypedDict(shape.clone())
}
