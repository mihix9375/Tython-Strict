//! Subscript, augmented subscript, and sequence unpacking assignment checks for Tython.

use std::collections::HashMap;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::{check_aug_dunder, check_setitem_dunder};
use crate::analysis::expr::guard::check_sub_usable;
use crate::analysis::expr::ops::{check_bin_op, widen_literal};
use crate::analysis::expr::subscript::check_subscript;
use crate::analysis::narrowing::canonical_key;
use crate::analysis::stmt::assign::assign_target_val;
use crate::syntax::ast::{BinOp, Expr, ExprKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::format::{format_type, format_type_pair};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, TType, TypedDictShape};

/// Map an augmented assignment operator string (`"+="`, etc.) to its `BinOp`.
pub(crate) fn aug_binop(op: &str) -> Option<BinOp>
{
    match op
    {
        "+=" => Some(BinOp::Add), "-=" => Some(BinOp::Sub), "*=" => Some(BinOp::Mult), "/=" => Some(BinOp::Div),
        "//=" => Some(BinOp::FloorDiv), "%=" => Some(BinOp::Mod), "**=" => Some(BinOp::Pow), "&=" => Some(BinOp::BitAnd),
        "|=" => Some(BinOp::BitOr), "^=" => Some(BinOp::BitXor), ">>=" => Some(BinOp::RShift), "<<=" => Some(BinOp::LShift),
        "@=" => Some(BinOp::MatMult), _ => None,
    }
}

pub(super) fn record_dict_key(container: &Expr, idx_expr: &Expr, ctx: &mut CheckContext)
{
    if let (ExprKind::Name(dname), Some(canon)) = (&container.kind, canonical_key(idx_expr)) { ctx.flow.facts.record_dict_key(dname.clone(), canon); }
}

fn try_user_setitem(cont_t: &TType, idx_t: &TType, rhs_t: &TType, err_node: &Expr, stmt_span: Span, ctx: &mut CheckContext) -> bool
{
    if !matches!(cont_t, TType::Class(_) | TType::Interface(_)) { return false; }
    if !check_setitem_dunder(cont_t, idx_t, rhs_t, err_node, ctx) { ctx.span_error(stmt_span, "TY204", format!("Type '{}' is immutable", format_type(cont_t))); }
    true
}

/// Check subscript assignment `container[key] = value` or augmented `container[key] += value` (`#27`).
pub(super) fn check_assign_subscript(
    target: &Expr, container: &Expr, slice: &SubscriptSlice, val_expr: &Expr,
    op: Option<&str>, stmt_span: Span, ctx: &mut CheckContext,
)
{
    if let Some(op_s) = op
    {
        let read_t = check_subscript(target, container, slice, ctx);
        let val_t = check_expr(val_expr, ctx, None);
        let res_t = aug_binop(op_s).map(|b| check_aug_dunder(b, &read_t, &val_t, target, ctx).unwrap_or_else(|| check_bin_op(b, &read_t, &val_t, val_expr, target, ctx))).unwrap_or(TType::Unknown);
        let Some(raw_c) = ctx.expr_types.get(&container.id).cloned() else { return; };
        let cont_t = widen_literal(&resolve_type(&raw_c, &ctx.type_env));
        if matches!(cont_t, TType::Never) || crate::types::query::contains_unknown(&cont_t, &ctx.type_env) || crate::types::query::is_possibly_none(&cont_t) { return; }
        let SubscriptSlice::Index(idx_expr) = slice else { ctx.span_error(stmt_span, "TY204", "Slice assignment is not supported"); return; };
        let idx_t = ctx.expr_types.get(&idx_expr.id).cloned().unwrap_or(TType::Unknown);
        let ts = crate::analysis::stmt::assign_union::expand_write_targets(&cont_t, &ctx.type_env);
        if ts.len() > 1 { crate::analysis::stmt::assign_union::check_union_subscript_write(&ts, target, container, slice, idx_expr, &idx_t, &val_t, val_expr, Some(op_s), stmt_span, ctx); return; }
        if try_user_setitem(&cont_t, &idx_t, &res_t, target, stmt_span, ctx) { return; }
        if let Some(ev) = check_slot_and_key(&cont_t, idx_expr, None, stmt_span, ctx) { check_write_val(&cont_t, container, idx_expr, &res_t, &ev, val_expr, ctx); }
        return;
    }
    let Some(raw_ct) = check_sub_usable(container, "subscript-assign", ctx) else { check_expr(val_expr, ctx, None); return; };
    let cont_t = match raw_ct { TType::TypeVar { bound: Some(b), .. } => (*b).clone(), o => o };
    if let SubscriptSlice::Slice { lower, upper, step } = slice { let vt = check_expr(val_expr, ctx, None); crate::analysis::stmt::assign_union::check_slice_assign(&cont_t, lower.as_deref(), upper.as_deref(), step.as_deref(), &vt, target, val_expr, stmt_span, ctx); return; }
    let SubscriptSlice::Index(idx_expr) = slice else { unreachable!(); };
    let key_exp = match &cont_t { TType::Dict(dk, _) => Some(dk.as_ref()), _ => None };
    let idx_t = check_expr(idx_expr, ctx, key_exp);
    let ts = crate::analysis::stmt::assign_union::expand_write_targets(&cont_t, &ctx.type_env);
    if ts.len() > 1 { let vt = check_expr(val_expr, ctx, None); crate::analysis::stmt::assign_union::check_union_subscript_write(&ts, target, container, slice, idx_expr, &idx_t, &vt, val_expr, None, stmt_span, ctx); return; }
    if matches!(&cont_t, TType::Class(_) | TType::Interface(_)) { let vt = check_expr(val_expr, ctx, None); try_user_setitem(&cont_t, &idx_t, &vt, target, stmt_span, ctx); return; }
    let exp_v = check_slot_and_key(&cont_t, idx_expr, Some(&idx_t), stmt_span, ctx);
    let vt = check_expr(val_expr, ctx, exp_v.as_ref());
    if let Some(ref ev) = exp_v { check_write_val(&cont_t, container, idx_expr, &vt, ev, val_expr, ctx); }
}

/// Check subscript assignment when RHS `val_t` is already evaluated (chained or unpacked targets).
pub(super) fn assign_subscript_val(
    container: &Expr, slice: &SubscriptSlice, val_t: &TType, val_span_expr: &Expr,
    stmt_span: Span, ctx: &mut CheckContext,
)
{
    let Some(raw_ct) = check_sub_usable(container, "subscript-assign", ctx) else { return; };
    let cont_t = match raw_ct { TType::TypeVar { bound: Some(b), .. } => (*b).clone(), o => o };
    let SubscriptSlice::Index(idx_expr) = slice else { ctx.span_error(stmt_span, "TY204", "Slice assignment is not supported"); return; };
    let key_exp = match &cont_t { TType::Dict(dk, _) => Some(dk.as_ref()), _ => None };
    let idx_t = check_expr(idx_expr, ctx, key_exp);
    let ts = crate::analysis::stmt::assign_union::expand_write_targets(&cont_t, &ctx.type_env);
    if ts.len() > 1 { crate::analysis::stmt::assign_union::check_union_subscript_write(&ts, val_span_expr, container, slice, idx_expr, &idx_t, val_t, val_span_expr, None, stmt_span, ctx); return; }
    if try_user_setitem(&cont_t, &idx_t, val_t, val_span_expr, stmt_span, ctx) { return; }
    if let Some(ev) = check_slot_and_key(&cont_t, idx_expr, Some(&idx_t), stmt_span, ctx) { check_write_val(&cont_t, container, idx_expr, val_t, &ev, val_span_expr, ctx); }
}

fn check_write_val(cont_t: &TType, container: &Expr, idx_expr: &Expr, vt: &TType, ev: &TType, err_expr: &Expr, ctx: &mut CheckContext)
{
    if !is_assignable(vt, ev, &ctx.type_env)
    {
        let (sa, sb) = format_type_pair(vt, ev, &ctx.type_env, &ctx.filename);
        crate::analysis::expr::guard::report_type_mismatch(err_expr, vt, ev, format!("Subscript expects '{sb}', got '{sa}'"), ctx);
    }
    if matches!(cont_t, TType::Dict(_, _) | TType::TypedDict(_))
    {
        if let Some(it) = ctx.expr_types.get(&idx_expr.id).cloned() { crate::analysis::effects::invalidate_nested_dunders(&it, &["__hash__", "__eq__"], ctx); }
        record_dict_key(container, idx_expr, ctx);
    }
}

pub(super) fn check_slot_and_key(cont_t: &TType, idx_expr: &Expr, idx_t: Option<&TType>, stmt_span: Span, ctx: &mut CheckContext) -> Option<TType>
{
    match cont_t
    {
        TType::List(elem) => { if let Some(it) = idx_t { if !is_assignable(it, &TType::int(), &ctx.type_env) { ctx.expr_error(idx_expr, "TY204", "List index must be int"); } } Some((**elem).clone()) }
        TType::Dict(dk, dv) => { if let Some(it) = idx_t { if !is_assignable(it, dk, &ctx.type_env) { ctx.expr_error(idx_expr, "TY204", "Dict key type mismatch"); } } Some((**dv).clone()) }
        TType::TypedDict(shape) => shape_slot_type(shape, idx_expr, ctx),
        _ => { ctx.span_error(stmt_span, "TY204", format!("Type '{}' is immutable", format_type(cont_t))); None }
    }
}

fn shape_slot_type(shape: &TypedDictShape, idx_expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    let ExprKind::Str(key) = &idx_expr.kind else { ctx.expr_error(idx_expr, "TY207", "TypedDict key must be a string literal"); return None; };
    let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let Some(spec) = f_map.get(key.as_str()) else { ctx.expr_error(idx_expr, "TY207", format!("Unknown key '{key}'")); return None; };
    Some(spec.ty.clone())
}

/// Unpack a sequence/tuple value across nested assignment targets (including `*rest`).
pub(super) fn assign_unpack(elts: &[Expr], val_t: &TType, val_expr: &Expr, span: Span, ctx: &mut CheckContext)
{
    let res = resolve_type(val_t, &ctx.type_env);
    let star_i = elts.iter().position(|e| matches!(e.kind, ExprKind::Starred(_)));
    let elem_ts: Vec<TType> = match &res
    {
        TType::Tuple { elems, variadic: false } => if let Some(si) = star_i
        {
            let min = elts.len() - 1;
            if elems.len() < min { ctx.span_error(span, "TY204", "Not enough values to unpack"); vec![TType::Never; elts.len()] }
            else
            {
                let mid_end = elems.len() - (min - si);
                let mut out = elems[..si].to_vec();
                out.push(TType::List(Box::new(if si == mid_end { TType::Never } else { make_union(elems[si..mid_end].to_vec()) })));
                out.extend(elems[mid_end..].iter().cloned());
                out
            }
        }
        else if elems.len() == elts.len() { elems.clone() }
        else { ctx.span_error(span, "TY204", format!("Expected {} values to unpack, got {}", elts.len(), elems.len())); vec![TType::Never; elts.len()] },
        TType::Never => vec![TType::Never; elts.len()],
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e) =>
            elts.iter().map(|sub| if matches!(sub.kind, ExprKind::Starred(_)) { TType::List(e.clone()) } else { (**e).clone() }).collect(),
        TType::Iterable(e) | TType::Iterator(e) =>
        {
            crate::analysis::effects::invalidate_iter(&res, val_expr, false, ctx);
            elts.iter().map(|sub| if matches!(sub.kind, ExprKind::Starred(_)) { TType::List(e.clone()) } else { (**e).clone() }).collect()
        }
        TType::Tuple { elems, variadic: true } => { let u = if elems.is_empty() { TType::Unknown } else { make_union(elems.clone()) }; elts.iter().map(|sub| if matches!(sub.kind, ExprKind::Starred(_)) { TType::List(Box::new(u.clone())) } else { u.clone() }).collect() }
        TType::Range => elts.iter().map(|sub| if matches!(sub.kind, ExprKind::Starred(_)) { TType::List(Box::new(TType::int())) } else { TType::int() }).collect(),
        TType::Class(c) if crate::analysis::decls::namedtuple::namedtuple_elems(c).is_some() => { let se = crate::analysis::decls::namedtuple::namedtuple_elems(c).unwrap_or_default(); if se.len() == elts.len() && star_i.is_none() { se } else { se.into_iter().take(elts.len()).collect() } }
        TType::Union(ms) if star_i.is_none() && !ms.is_empty() && ms.iter().all(|m| matches!(resolve_type(m, &ctx.type_env), TType::Tuple { elems, variadic: false } if elems.len() == elts.len())) =>
            (0..elts.len()).map(|i| make_union(ms.iter().filter_map(|m| if let TType::Tuple { elems, .. } = resolve_type(m, &ctx.type_env) { elems.get(i).cloned() } else { None }).collect())).collect(),
        _ =>
        {
            let u = iter_elem_type(&res, val_expr, ctx);
            elts.iter().map(|sub| if matches!(sub.kind, ExprKind::Starred(_)) { TType::List(Box::new(u.clone())) } else { u.clone() }).collect()
        }
    };
    for (sub, et) in elts.iter().zip(elem_ts.iter())
    {
        if let ExprKind::Starred(inner) = &sub.kind { assign_target_val(inner, et, val_expr, span, ctx); }
        else { assign_target_val(sub, et, val_expr, span, ctx); }
    }
}

/// Reject deleting required keys (or non-literal keys) from a `TypedDict` (`#105`).
pub(super) fn check_del_typed_dict(cont_t: &TType, slice: &SubscriptSlice, target: &Expr, ctx: &mut CheckContext)
{
    let TType::TypedDict(shape) = cont_t else { return; };
    let SubscriptSlice::Index(idx_expr) = slice else { ctx.expr_error(target, "TY207", "Cannot slice-delete TypedDict"); return; };
    let ExprKind::Str(key) = &idx_expr.kind else { ctx.expr_error(idx_expr, "TY207", "TypedDict key must be a string literal"); return; };
    match shape.fields.iter().find(|f| f.name == *key)
    {
        None => ctx.expr_error(idx_expr, "TY207", format!("Unknown key '{key}'")),
        Some(spec) if spec.required => ctx.expr_error(target, "TY207", format!("Cannot delete required key '{key}' from TypedDict")),
        Some(_) => {}
    }
}
