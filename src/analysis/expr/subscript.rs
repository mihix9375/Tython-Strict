//! Subscript and slice expression checking for Tython.

use std::collections::HashMap;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_extra::try_type_subscript;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::check_getitem_dunder;
use crate::analysis::narrowing::canonical_key;
use crate::syntax::ast::{Expr, ExprKind, SubscriptSlice, UnaryOp};
use crate::types::format::format_type;
use crate::types::subtyping::is_assignable;
use crate::types::typesys::{make_union, FieldSpec, Primitive, TType, TypedDictShape};

pub(crate) use crate::analysis::expr::guard::check_sub_usable;

fn extract_const_int(expr: &Expr) -> Option<i64>
{
    match &expr.kind
    {
        ExprKind::Int(s) => s.parse::<i64>().ok(),
        ExprKind::Unary { op: UnaryOp::Neg, operand } => if let ExprKind::Int(s) = &operand.kind { format!("-{s}").parse::<i64>().ok() } else { None },
        ExprKind::Unary { op: UnaryOp::Pos, operand } => extract_const_int(operand),
        _ => None,
    }
}

fn check_int_idx(idx_expr: &Expr, idx_t: &TType, label: &str, ctx: &mut CheckContext)
{
    if !is_assignable(idx_t, &TType::int(), &ctx.type_env) { ctx.expr_error(idx_expr, "TY204", format!("{label} index must be int, got {}", format_type(idx_t))); }
}

/// Type-check indexing and slicing on an already-evaluated container type (for union aug-assign).
pub(crate) fn check_subscript_on_type(val_t: &TType, expr: &Expr, slice: &SubscriptSlice, ctx: &mut CheckContext) -> TType
{
    let idx_expr = match slice
    {
        SubscriptSlice::Slice { lower, upper, step } => return check_slice(val_t, lower.as_deref(), upper.as_deref(), step.as_deref(), expr, ctx),
        SubscriptSlice::Index(idx) => idx,
    };
    let idx_t = ctx.expr_types.get(&idx_expr.id).cloned().unwrap_or(TType::Unknown);
    match val_t
    {
        TType::List(e) | TType::Sequence(e) => (**e).clone(), TType::Range => TType::int(),
        TType::Primitive(Primitive::Str) => TType::str(), TType::Primitive(Primitive::Bytes) => TType::int(),
        TType::Tuple { elems, variadic } => check_tuple_index(elems, *variadic, idx_expr, &idx_t, ctx),
        TType::Dict(_, dv) => (**dv).clone(),
        TType::Mapping(kv) => kv.1.clone(),
        TType::TypedDict(shape) => shape.fields.iter().find(|f| matches!(&idx_expr.kind, ExprKind::Str(k) if k == &f.name)).map_or(TType::Never, |f| f.ty.clone()),
        TType::Class(_) | TType::Interface(_) => check_getitem_dunder(val_t, &idx_t, idx_expr, ctx).unwrap_or(TType::Never),
        _ => TType::Never,
    }
}

/// Type-check indexing and slicing with safe dict, `TypedDictShape`, and key-expected enforcement.
pub(crate) fn check_subscript(expr: &Expr, value: &Expr, slice: &SubscriptSlice, ctx: &mut CheckContext) -> TType
{
    let Some(val_t) = check_sub_usable(value, "index", ctx) else { return TType::Never; };
    if let (TType::Type(inner), SubscriptSlice::Index(idx)) = (&val_t, slice)
    {
        if let TType::Class(ec) = crate::types::subtyping::resolve_type(inner, &ctx.type_env)
        {
            if ec.enum_members.is_some()
            {
                let kt = check_expr(idx, ctx, Some(&TType::str()));
                if !is_assignable(&kt, &TType::str(), &ctx.type_env) { ctx.expr_error(idx, "TY204", format!("Enum lookup key must be str, got {}", format_type(&kt))); }
                return TType::Class(ec);
            }
        }
        return try_type_subscript(inner, idx, expr.span, ctx);
    }
    let val_t = match val_t { TType::TypeVar { bound: Some(b), .. } => (*b).clone(), o => o };
    let idx_expr = match slice
    {
        SubscriptSlice::Slice { lower, upper, step } => return check_slice(&val_t, lower.as_deref(), upper.as_deref(), step.as_deref(), expr, ctx),
        SubscriptSlice::Index(idx) => idx,
    };
    let key_exp = match &val_t { TType::Dict(dk, _) => Some(dk.as_ref()), TType::Mapping(kv) => Some(&kv.0), _ => None };
    let idx_t = check_expr(idx_expr, ctx, key_exp);
    check_index_ty(&val_t, value, idx_expr, &idx_t, expr, ctx)
}

fn check_index_ty(val_t: &TType, value: &Expr, idx_expr: &Expr, idx_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    match val_t
    {
        TType::Union(ms) => make_union(ms.iter().map(|m| check_index_ty(m, value, idx_expr, idx_t, expr, ctx)).collect()),
        TType::List(elem) | TType::Sequence(elem) => { check_int_idx(idx_expr, idx_t, "Sequence", ctx); (**elem).clone() }
        TType::Range => { check_int_idx(idx_expr, idx_t, "range", ctx); TType::int() }
        TType::Primitive(Primitive::Str) => { check_int_idx(idx_expr, idx_t, "str", ctx); TType::str() }
        TType::Primitive(Primitive::Bytes) => { check_int_idx(idx_expr, idx_t, "bytes", ctx); TType::int() }
        TType::Tuple { elems, variadic } => check_tuple_index(elems, *variadic, idx_expr, idx_t, ctx),
        TType::Dict(dk, dv) => check_kv_index("Dict", dk, dv, value, idx_expr, idx_t, expr, ctx),
        TType::Mapping(kv) => check_kv_index("Mapping", &kv.0, &kv.1, value, idx_expr, idx_t, expr, ctx),
        TType::TypedDict(shape) => check_shape_index(shape, value, idx_expr, expr, ctx),
        TType::Class(c) if crate::analysis::decls::namedtuple::namedtuple_elems(c).is_some() => { let es = crate::analysis::decls::namedtuple::namedtuple_elems(c).unwrap_or_default(); check_tuple_index(&es, false, idx_expr, idx_t, ctx) }
        TType::Class(_) | TType::Interface(_) =>
            check_getitem_dunder(val_t, idx_t, idx_expr, ctx)
                .unwrap_or_else(|| { ctx.expr_error(expr, "TY204", format!("Type '{}' is not subscriptable", format_type(val_t))); TType::Never }),
        _ => { ctx.expr_error(expr, "TY204", format!("Type '{}' is not subscriptable", format_type(val_t))); TType::Never }
    }
}

fn check_slice(
    val_t: &TType, lower: Option<&Expr>, upper: Option<&Expr>, step: Option<&Expr>,
    expr: &Expr, ctx: &mut CheckContext,
) -> TType
{
    let bound_t = make_union(vec![TType::int(), TType::none()]);
    for part in [lower, upper, step].into_iter().flatten()
    {
        let pt = check_expr(part, ctx, Some(&bound_t));
        if !is_assignable(&pt, &bound_t, &ctx.type_env) { ctx.expr_error(part, "TY204", format!("Slice bound must be int or None, got {}", format_type(&pt))); }
    }
    if let Some(st) = step { if extract_const_int(st) == Some(0) { ctx.expr_error(st, "TY204", "Slice step cannot be zero"); } }
    match val_t
    {
        TType::List(_) | TType::Sequence(_) | TType::Range | TType::Primitive(Primitive::Str | Primitive::Bytes) => val_t.clone(),
        TType::Tuple { elems, variadic } =>
        {
            if *variadic || elems.is_empty() { return val_t.clone(); }
            TType::Tuple { elems: vec![make_union(elems.clone())], variadic: true }
        }
        TType::Class(_) | TType::Interface(_) =>
            check_getitem_dunder(val_t, &crate::analysis::builtins_types::slice_class_type(), expr, ctx)
                .unwrap_or_else(|| { ctx.expr_error(expr, "TY204", format!("Type '{}' does not support slicing", format_type(val_t))); TType::Never }),
        _ =>
        {
            ctx.expr_error(expr, "TY204", format!("Type '{}' does not support slicing", format_type(val_t)));
            TType::Never
        }
    }
}

fn check_tuple_index(elems: &[TType], variadic: bool, idx_expr: &Expr, idx_t: &TType, ctx: &mut CheckContext) -> TType
{
    if !is_assignable(idx_t, &TType::int(), &ctx.type_env)
    {
        ctx.expr_error(idx_expr, "TY204", format!("Tuple index must be int, got {}", format_type(idx_t)));
        return TType::Never;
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
        return TType::Never;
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
