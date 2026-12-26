//! Unary, binary, and comparison expression checking for Tython.

use crate::analysis::builtins::is_possibly_none;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{BinOp, Expr, ExprKind, UnaryOp};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, FieldSpec, LiteralVal, Primitive, TType, TypedDictShape};

pub(crate) use crate::analysis::_cmp_check::check_compare;

/// Widen `TType::Literal` to its underlying primitive type for operator checks.
pub(crate) fn widen_literal(ty: &TType) -> TType
{
    match ty
    {
        TType::Literal(LiteralVal::Bool(_)) => TType::bool(),
        TType::Literal(LiteralVal::Int(_)) => TType::int(),
        TType::Literal(LiteralVal::Str(_)) => TType::str(),
        TType::Literal(LiteralVal::Bytes(_)) => TType::bytes(),
        other => other.clone(),
    }
}

pub(super) fn flatten_members(ty: &TType) -> Vec<TType>
{
    match ty
    {
        TType::Union(ms) => ms.iter().flat_map(flatten_members).collect(),
        other => vec![other.clone()],
    }
}

pub(super) fn check_usable(ty: &TType, expr: &Expr, ctx: &mut CheckContext, op_desc: &str) -> Option<TType>
{
    let res = resolve_type(ty, &ctx.type_env);
    if matches!(res, TType::Never) { return None; }
    let has_unk = matches!(res, TType::Unknown)
        || matches!(&res, TType::Union(ms) if ms.iter().any(|m| matches!(resolve_type(m, &ctx.type_env), TType::Unknown)));
    if has_unk
    {
        ctx.expr_error(expr, "TY205", format!("Cannot {op_desc} value of type 'unknown' without narrowing"));
        return None;
    }
    if is_possibly_none(&res)
    {
        ctx.expr_error(expr, "TY206", format!("Cannot {op_desc} possibly None type '{}'", format_type(&res)));
        return None;
    }
    Some(res)
}

/// Type-check unary operator `op` given the already-checked `op_t` (`#21`, `#55`).
pub(crate) fn check_unary_op_ty(op: UnaryOp, op_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if op == UnaryOp::Not { crate::analysis::_order_check_ext::check_truthy(op_t, expr, ctx); return TType::bool(); }
    let Some(res) = check_usable(op_t, expr, ctx, "apply unary operator to") else { return TType::Never; };
    let mut out = Vec::new();
    for m in flatten_members(&res)
    {
        let w = widen_literal(&m);
        if let Some(dt) = crate::analysis::_dunder_ops::check_unary_dunder(op, &w, expr, ctx) { out.push(dt); continue; }
        let ok = if op == UnaryOp::BitNot { w == TType::int() } else { matches!(w, TType::Primitive(Primitive::Int | Primitive::Float)) };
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

pub(super) fn is_num(ty: &TType) -> bool { matches!(ty, TType::Primitive(Primitive::Int | Primitive::Float)) }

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
    op: BinOp,
    left_t: &TType,
    right_t: &TType,
    right_expr: &Expr,
    expr: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    let lr = check_usable(left_t, expr, ctx, "apply binary operator to");
    let rr = check_usable(right_t, expr, ctx, "apply binary operator to");
    let (Some(lr), Some(rr)) = (lr, rr) else { return TType::Never; };
    let (lmems, rmems) = (flatten_members(&lr), flatten_members(&rr));
    let mut out = Vec::new();
    for lm in &lmems
    {
        let lt = widen_literal(lm);
        for rm in &rmems
        {
            let rt = widen_literal(rm);
            let res_opt = bin_single(op, &lt, &rt, right_expr)
                .or_else(|| crate::analysis::_dunder_ops::check_binop_dunder(op, &lt, &rt, expr, ctx));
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
        {
            Some(TType::Set(Box::new(make_union(vec![(**le).clone(), (**re).clone()]))))
        }
        (BinOp::Sub, TType::Set(le), TType::Set(_)) => Some(TType::Set(le.clone())),
        (BinOp::BitOr, TType::Dict(lk, lv), TType::Dict(rk, rv)) =>
        {
            Some(TType::Dict(Box::new(make_union(vec![(**lk).clone(), (**rk).clone()])), Box::new(make_union(vec![(**lv).clone(), (**rv).clone()]))))
        }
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
