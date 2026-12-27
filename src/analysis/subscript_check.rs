//! Subscript and slice expression checking for Tython.

use std::collections::HashMap;

use crate::analysis::_ops_check::widen_literal;
use crate::analysis::builtins::is_possibly_none;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::canonical_key;
use crate::syntax::ast::{Expr, ExprKind, SubscriptSlice, UnaryOp};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, Primitive, TType, TypedDictShape};

/// Resolve subscript receiver type and reject `Never`, `Unknown`, or `None`.
pub(crate) fn check_sub_usable(expr: &Expr, desc: &str, ctx: &mut CheckContext) -> Option<TType>
{
    let raw = check_expr(expr, ctx, None);
    let ty = widen_literal(&resolve_type(&raw, &ctx.type_env));
    if matches!(ty, TType::Never) { return None; }
    let has_unk = matches!(ty, TType::Unknown)
        || matches!(&ty, TType::Union(ms) if ms.iter().any(|m| matches!(resolve_type(m, &ctx.type_env), TType::Unknown)));
    if has_unk
    {
        ctx.expr_error(expr, "TY205", format!("Cannot {desc} 'unknown' without narrowing"));
        return None;
    }
    if is_possibly_none(&ty)
    {
        ctx.expr_error(expr, "TY206", format!("Cannot {desc} possibly None '{}'", format_type(&ty)));
        return None;
    }
    Some(ty)
}

fn extract_const_int(expr: &Expr) -> Option<i64>
{
    match &expr.kind
    {
        ExprKind::Int(s) => s.parse::<i64>().ok(),
        ExprKind::Unary { op: UnaryOp::Neg, operand } =>
        {
            if let ExprKind::Int(s) = &operand.kind { format!("-{s}").parse::<i64>().ok() } else { None }
        }
        ExprKind::Unary { op: UnaryOp::Pos, operand } => extract_const_int(operand),
        _ => None,
    }
}

fn check_int_idx(idx_expr: &Expr, idx_t: &TType, label: &str, ctx: &mut CheckContext)
{
    if !is_assignable(idx_t, &TType::int(), &ctx.type_env)
    {
        ctx.expr_error(idx_expr, "TY204", format!("{label} index must be int, got {}", format_type(idx_t)));
    }
}

/// Type-check indexing and slicing with safe dict and `TypedDictShape` enforcement.
pub(crate) fn check_subscript(expr: &Expr, value: &Expr, slice: &SubscriptSlice, ctx: &mut CheckContext) -> TType
{
    let Some(val_t) = check_sub_usable(value, "index", ctx) else { return TType::Never; };
    if let (TType::Type(inner), SubscriptSlice::Index(idx)) = (&val_t, slice)
    {
        return crate::analysis::_call_extra::try_type_subscript(inner, idx, expr.span, ctx);
    }
    let idx_expr = match slice
    {
        SubscriptSlice::Slice { lower, upper, step } =>
        {
            return check_slice(&val_t, lower.as_deref(), upper.as_deref(), step.as_deref(), expr, ctx);
        }
        SubscriptSlice::Index(idx) => idx,
    };
    let idx_t = check_expr(idx_expr, ctx, None);
    match &val_t
    {
        TType::List(elem) | TType::Sequence(elem) => { check_int_idx(idx_expr, &idx_t, "Sequence", ctx); (**elem).clone() }
        TType::Range => { check_int_idx(idx_expr, &idx_t, "range", ctx); TType::int() }
        TType::Primitive(Primitive::Str) => { check_int_idx(idx_expr, &idx_t, "str", ctx); TType::str() }
        TType::Primitive(Primitive::Bytes) => { check_int_idx(idx_expr, &idx_t, "bytes", ctx); TType::int() }
        TType::Tuple { elems, variadic } => check_tuple_index(elems, *variadic, idx_expr, &idx_t, ctx),
        TType::Dict(dk, dv) => check_kv_index("Dict", dk, dv, value, idx_expr, &idx_t, expr, ctx),
        TType::Mapping(kv) => check_kv_index("Mapping", &kv.0, &kv.1, value, idx_expr, &idx_t, expr, ctx),
        TType::TypedDict(shape) => check_shape_index(shape, value, idx_expr, expr, ctx),
        TType::Class(_) | TType::Interface(_) =>
            crate::analysis::_dunder_ops::check_getitem_dunder(&val_t, &idx_t, idx_expr, ctx)
                .unwrap_or_else(|| { ctx.expr_error(expr, "TY204", format!("Type '{}' is not subscriptable", format_type(&val_t))); TType::Unknown }),
        _ =>
        {
            ctx.expr_error(expr, "TY204", format!("Type '{}' is not subscriptable", format_type(&val_t)));
            TType::Unknown
        }
    }
}

fn check_slice(
    val_t: &TType,
    lower: Option<&Expr>,
    upper: Option<&Expr>,
    step: Option<&Expr>,
    expr: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    let bound_t = make_union(vec![TType::int(), TType::none()]);
    for part in [lower, upper, step].into_iter().flatten()
    {
        let pt = check_expr(part, ctx, Some(&bound_t));
        if !is_assignable(&pt, &bound_t, &ctx.type_env)
        {
            ctx.expr_error(part, "TY204", format!("Slice bound must be int or None, got {}", format_type(&pt)));
        }
    }
    if let Some(st) = step
    {
        if extract_const_int(st) == Some(0) { ctx.expr_error(st, "TY204", "Slice step cannot be zero"); }
    }
    match val_t
    {
        TType::List(_) | TType::Sequence(_) | TType::Range | TType::Primitive(Primitive::Str | Primitive::Bytes) => val_t.clone(),
        TType::Tuple { elems, variadic } =>
        {
            if *variadic || elems.is_empty() { return val_t.clone(); }
            TType::Tuple { elems: vec![make_union(elems.clone())], variadic: true }
        }
        _ =>
        {
            ctx.expr_error(expr, "TY204", format!("Type '{}' does not support slicing", format_type(val_t)));
            TType::Unknown
        }
    }
}

fn check_tuple_index(elems: &[TType], variadic: bool, idx_expr: &Expr, idx_t: &TType, ctx: &mut CheckContext) -> TType
{
    if !is_assignable(idx_t, &TType::int(), &ctx.type_env)
    {
        ctx.expr_error(idx_expr, "TY204", format!("Tuple index must be int, got {}", format_type(idx_t)));
        return TType::Unknown;
    }
    if variadic { return elems.first().cloned().unwrap_or(TType::Unknown); }
    if let Some(idx) = extract_const_int(idx_expr)
    {
        let len = elems.len() as i64;
        if -len <= idx && idx < len
        {
            let pos = if idx < 0 { (len + idx) as usize } else { idx as usize };
            return elems[pos].clone();
        }
        ctx.expr_error(idx_expr, "TY204", format!("Tuple index {idx} out of range"));
        return TType::Unknown;
    }
    if elems.is_empty() { TType::Unknown } else { make_union(elems.to_vec()) }
}

fn check_kv_index(label: &str, dk: &TType, dv: &TType, value: &Expr, idx_expr: &Expr, idx_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if !is_assignable(idx_t, dk, &ctx.type_env) { ctx.expr_error(idx_expr, "TY204", format!("{label} key type '{}' mismatch", format_type(idx_t))); }
    crate::analysis::effects::invalidate_nested_dunders(idx_t, &["__hash__", "__eq__"], ctx);
    if !is_key_narrowed(value, idx_expr, ctx) { ctx.expr_error(expr, "TY207", format!("Unsafe {} indexing; use .get() or check 'key in d'", label.to_ascii_lowercase())); }
    dv.clone()
}

fn is_key_narrowed(container: &Expr, key_expr: &Expr, ctx: &CheckContext) -> bool
{
    let ExprKind::Name(cname) = &container.kind else { return false; };
    let Some(canon) = canonical_key(key_expr) else { return false; };
    ctx.flow.facts.has_dict_key(cname, &canon)
}

fn check_shape_index(shape: &TypedDictShape, container: &Expr, key_expr: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let ExprKind::Str(key) = &key_expr.kind else
    {
        ctx.expr_error(key_expr, "TY207", "TypedDict index key must be a string literal");
        return TType::Never;
    };
    let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let Some(spec) = f_map.get(key.as_str()) else
    {
        let label = shape.name.as_deref().unwrap_or("dict shape");
        ctx.expr_error(key_expr, "TY207", format!("Unknown key '{key}' on {label}"));
        return TType::Never;
    };
    if !spec.required && !is_key_narrowed(container, key_expr, ctx)
    {
        ctx.expr_error(expr, "TY207", format!("Optional key '{key}' may be missing; use .get() or check '{key} in ...'"));
    }
    spec.ty.clone()
}
