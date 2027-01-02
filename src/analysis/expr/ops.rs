//! Unary and binary operator checking for Tython.

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::dunders::{check_binop_dunder, check_unary_dunder};
use crate::analysis::expr::guard::require_usable;
use crate::syntax::ast::{BinOp, Expr, ExprKind, UnaryOp};
use crate::types::format::format_type;
use crate::types::query;
use crate::types::typesys::{make_union, FieldSpec, Primitive, TType, TypedDictShape};

pub(crate) use crate::analysis::expr::cmp::check_compare;
pub(crate) use crate::types::query::widen_literal;

pub(crate) fn flatten_members(ty: &TType) -> Vec<TType> { query::flatten_union(ty) }
pub(super) fn is_num(ty: &TType) -> bool { query::is_numeric(ty) }

fn unwrap_prim_or_bound(ty: &TType) -> TType
{
    match widen_literal(ty)
    {
        TType::TypeVar { bound: Some(b), .. } => unwrap_prim_or_bound(&b),
        TType::Class(c) if !c.is_enum_flag => c.base_types.iter().find(|bt| matches!(bt, TType::Primitive(_))).cloned().unwrap_or(TType::Class(c)),
        o => o,
    }
}

/// Type-check unary operator `op` given the already-checked `op_t` (`#21`, `#55`).
pub(crate) fn check_unary_op_ty(op: UnaryOp, op_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if op == UnaryOp::Not { crate::analysis::expr::runtime_checks::check_truthy(op_t, expr, ctx); return TType::bool(); }
    let Some(res) = require_usable(op_t, expr, "apply unary operator to", ctx) else { return TType::Never; };
    let mut out = Vec::new();
    for m in flatten_members(&res)
    {
        let raw_w = widen_literal(&m);
        if op == UnaryOp::BitNot && matches!(&raw_w, TType::Class(c) if c.is_enum_flag) { out.push(raw_w); continue; }
        let w = unwrap_prim_or_bound(&raw_w);
        if let Some(dt) = check_unary_dunder(op, &raw_w, expr, ctx) { out.push(dt); continue; }
        let ok = if op == UnaryOp::BitNot { w == TType::int() } else { matches!(w, TType::Primitive(Primitive::Int | Primitive::Float | Primitive::Complex)) };
        if !ok
        {
            let msg = if op == UnaryOp::BitNot { format!("Unary '~' requires int, got '{}'", format_type(&res)) }
            else { format!("Unary operator invalid for '{}'", format_type(&res)) };
            ctx.expr_error(expr, "TY204", msg);
            return TType::Never;
        }
        out.push(w);
    }
    make_union(out)
}

fn is_nonneg_int_literal(mut expr: &Expr) -> bool
{
    while let ExprKind::Unary { op: UnaryOp::Pos, operand } = &expr.kind { expr = operand; }
    match &expr.kind
    {
        ExprKind::Int(s) => !s.starts_with('-'),
        ExprKind::Unary { op: UnaryOp::Neg, operand } => matches!(&operand.kind, ExprKind::Int(s) if s == "0"),
        _ => false,
    }
}

/// Type-check a binary operation distributing over union operands (`#29`, `#55`).
pub(crate) fn check_bin_op(
    op: BinOp, left_t: &TType, right_t: &TType, right_expr: &Expr, expr: &Expr, ctx: &mut CheckContext,
) -> TType
{
    let lr = require_usable(left_t, expr, "apply binary operator to", ctx);
    let rr = require_usable(right_t, expr, "apply binary operator to", ctx);
    let (Some(lr), Some(rr)) = (lr, rr) else { return TType::Never; };
    let (lmems, rmems) = (flatten_members(&lr), flatten_members(&rr));
    let mut out = Vec::new();
    for lm in &lmems
    {
        let lraw = widen_literal(lm);
        for rm in &rmems
        {
            let rraw = widen_literal(rm);
            let res_opt = if matches!(op, BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor)
                && matches!((&lraw, &rraw), (TType::Class(a), TType::Class(b)) if a.is_enum_flag && a.def_id == b.def_id)
            { Some(lraw.clone()) }
            else
            {
                let lt = match &lraw { TType::Class(c) => c.base_types.iter().find(|bt| matches!(bt, TType::Primitive(_))).cloned().unwrap_or_else(|| lraw.clone()), _ => unwrap_prim_or_bound(&lraw) };
                let rt = match &rraw { TType::Class(c) => c.base_types.iter().find(|bt| matches!(bt, TType::Primitive(_))).cloned().unwrap_or_else(|| rraw.clone()), _ => unwrap_prim_or_bound(&rraw) };
                bin_single(op, &lt, &rt, right_expr).or_else(|| check_binop_dunder(op, &lraw, &rraw, expr, ctx))
            };
            let Some(res) = res_opt else
            {
                ctx.expr_error(expr, "TY204", format!("Unsupported operand types '{}' and '{}'", format_type(&lr), format_type(&rr)));
                return TType::Never;
            };
            if !out.contains(&res) { out.push(res); }
        }
    }
    make_union(out)
}

fn bin_single(op: BinOp, lt: &TType, rt: &TType, right_expr: &Expr) -> Option<TType>
{
    if matches!(lt, TType::Primitive(Primitive::Int | Primitive::Float | Primitive::Complex))
        && matches!(rt, TType::Primitive(Primitive::Int | Primitive::Float | Primitive::Complex))
        && (lt == &TType::complex() || rt == &TType::complex())
    {
        return matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mult | BinOp::Div | BinOp::Pow).then(TType::complex);
    }
    if is_num(lt) && is_num(rt)
    {
        return match op
        {
            BinOp::Div => Some(TType::float()),
            BinOp::Pow if lt == &TType::int() && rt == &TType::int() =>
            {
                Some(if is_nonneg_int_literal(right_expr) { TType::int() } else { make_union(vec![TType::int(), TType::float()]) })
            }
            BinOp::Add | BinOp::Sub | BinOp::Mult | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow =>
            {
                Some(if lt == &TType::int() && rt == &TType::int() { TType::int() } else { TType::float() })
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::LShift | BinOp::RShift if lt == &TType::int() && rt == &TType::int() => Some(TType::int()),
            _ => None,
        };
    }
    match (op, lt, rt)
    {
        (BinOp::Add, TType::Primitive(Primitive::Str), TType::Primitive(Primitive::Str)) => Some(TType::str()),
        (BinOp::Add, TType::Primitive(Primitive::Bytes), TType::Primitive(Primitive::Bytes)) => Some(TType::bytes()),
        (BinOp::Add, TType::List(le), TType::List(re)) => Some(TType::List(Box::new(make_union(vec![(**le).clone(), (**re).clone()])))),
        (BinOp::Add, TType::Tuple { elems: le, variadic: false }, TType::Tuple { elems: re, variadic: false }) =>
        {
            let mut c = le.clone();
            c.extend(re.iter().cloned());
            Some(TType::Tuple { elems: c, variadic: false })
        }
        (BinOp::Mult, TType::Primitive(Primitive::Str), TType::Primitive(Primitive::Int))
        | (BinOp::Mult, TType::Primitive(Primitive::Int), TType::Primitive(Primitive::Str)) => Some(TType::str()),
        (BinOp::Mult, TType::Primitive(Primitive::Bytes), TType::Primitive(Primitive::Int))
        | (BinOp::Mult, TType::Primitive(Primitive::Int), TType::Primitive(Primitive::Bytes)) => Some(TType::bytes()),
        (BinOp::Mult, TType::List(_), TType::Primitive(Primitive::Int)) => Some(lt.clone()),
        (BinOp::Mult, TType::Primitive(Primitive::Int), TType::List(_)) => Some(rt.clone()),
        (BinOp::Mult, TType::Tuple { elems, .. }, TType::Primitive(Primitive::Int))
        | (BinOp::Mult, TType::Primitive(Primitive::Int), TType::Tuple { elems, .. }) =>
        {
            if elems.is_empty() { Some(TType::Tuple { elems: Vec::new(), variadic: false }) }
            else { Some(TType::Tuple { elems: vec![make_union(elems.clone())], variadic: true }) }
        }
        (BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor, TType::Set(le), TType::Set(re)) =>
            Some(TType::Set(Box::new(make_union(vec![(**le).clone(), (**re).clone()])))),
        (BinOp::Sub, TType::Set(le), TType::Set(_)) => Some(TType::Set(le.clone())),
        (BinOp::BitOr, TType::Dict(lk, lv), TType::Dict(rk, rv)) =>
            Some(TType::Dict(Box::new(make_union(vec![(**lk).clone(), (**rk).clone()])), Box::new(make_union(vec![(**lv).clone(), (**rv).clone()])))),
        (BinOp::BitOr, TType::TypedDict(ls), TType::TypedDict(rs)) => Some(merge_td_shapes(ls, rs)),
        (BinOp::BitOr, TType::Dict(dk, dv), TType::TypedDict(s))
        | (BinOp::BitOr, TType::TypedDict(s), TType::Dict(dk, dv)) =>
        {
            let mut vs = vec![(**dv).clone()];
            for f in &s.fields { vs.push(f.ty.clone()); }
            Some(TType::Dict(Box::new(make_union(vec![(**dk).clone(), TType::str()])), Box::new(make_union(vs))))
        }
        _ => None,
    }
}

fn merge_td_shapes(ls: &TypedDictShape, rs: &TypedDictShape) -> TType
{
    let mut fields: Vec<FieldSpec> = ls.fields.clone();
    for rf in &rs.fields
    {
        if let Some(lf) = fields.iter_mut().find(|f| f.name == rf.name)
        {
            lf.ty = if rf.required { rf.ty.clone() } else { make_union(vec![lf.ty.clone(), rf.ty.clone()]) };
            lf.required |= rf.required;
        }
        else { fields.push(rf.clone()); }
    }
    TType::TypedDict(TypedDictShape { name: None, fields })
}
