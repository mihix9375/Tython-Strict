//! Unary, binary, and comparison expression checking for Tython.

use crate::analysis::builtins::is_possibly_none;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{BinOp, CmpOp, Expr, UnaryOp};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, Primitive, TType};

/// Widen `TType::Literal` to its underlying primitive type for operator checks.
pub(crate) fn widen_literal(ty: &TType) -> TType
{
    match ty
    {
        TType::Literal(v) => match v
        {
            crate::types::typesys::LiteralVal::Bool(_) => TType::bool(),
            crate::types::typesys::LiteralVal::Int(_) => TType::int(),
            crate::types::typesys::LiteralVal::Str(_) => TType::str(),
        },
        other => other.clone(),
    }
}

fn check_usable(ty: &TType, expr: &Expr, ctx: &mut CheckContext, op_desc: &str) -> Option<TType>
{
    let res = resolve_type(ty, &ctx.type_env);
    if matches!(res, TType::Never) { return None; }
    if matches!(res, TType::Unknown)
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

/// Type-check unary operators (`+`, `-`, `~`, `not`).
pub(crate) fn check_unary_op(op: UnaryOp, operand: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let op_t = check_expr(operand, ctx, None);
    if op == UnaryOp::Not { return TType::bool(); }
    let Some(res) = check_usable(&op_t, expr, ctx, "apply unary operator to") else { return TType::Never; };
    let w = widen_literal(&res);
    if op == UnaryOp::BitNot
    {
        if w == TType::int() { return TType::int(); }
        ctx.expr_error(expr, "TY204", format!("Unary '~' requires int, got '{}'", format_type(&res)));
        return TType::Never;
    }
    if matches!(w, TType::Primitive(Primitive::Int | Primitive::Float)) { return w; }
    ctx.expr_error(expr, "TY204", format!("Unary operator invalid for '{}'", format_type(&res)));
    TType::Never
}

fn is_num(ty: &TType) -> bool
{
    matches!(ty, TType::Primitive(Primitive::Int | Primitive::Float))
}

/// Type-check a binary operation given operand types.
pub(crate) fn check_bin_op(
    op: BinOp,
    left_t: &TType,
    right_t: &TType,
    expr: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    let lr = check_usable(left_t, expr, ctx, "apply binary operator to");
    let rr = check_usable(right_t, expr, ctx, "apply binary operator to");
    let (Some(lr), Some(rr)) = (lr, rr) else { return TType::Never; };
    let (lt, rt) = (widen_literal(&lr), widen_literal(&rr));
    match op
    {
        BinOp::Div if is_num(&lt) && is_num(&rt) => return TType::float(),
        BinOp::Sub | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow =>
        {
            if lt == TType::int() && rt == TType::int() { return TType::int(); }
            if is_num(&lt) && is_num(&rt) { return TType::float(); }
        }
        BinOp::Add => if let Some(res) = check_add(&lt, &rt) { return res; },
        BinOp::Mult => if let Some(res) = check_mult(&lt, &rt) { return res; },
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor =>
        {
            if lt == TType::int() && rt == TType::int() { return TType::int(); }
            if let (TType::Set(le), TType::Set(re)) = (&lt, &rt)
            {
                let elem = if le == re { (**le).clone() } else { make_union(vec![(**le).clone(), (**re).clone()]) };
                return TType::Set(Box::new(elem));
            }
        }
        BinOp::LShift | BinOp::RShift if lt == TType::int() && rt == TType::int() => return TType::int(),
        _ => {}
    }
    ctx.expr_error(
        expr, "TY204",
        format!("Unsupported operand types '{}' and '{}'", format_type(&lr), format_type(&rr)),
    );
    TType::Never
}

fn check_add(lt: &TType, rt: &TType) -> Option<TType>
{
    if lt == &TType::int() && rt == &TType::int() { return Some(TType::int()); }
    if is_num(lt) && is_num(rt) { return Some(TType::float()); }
    if lt == &TType::str() && rt == &TType::str() { return Some(TType::str()); }
    if lt == &TType::bytes() && rt == &TType::bytes() { return Some(TType::bytes()); }
    if let (TType::List(le), TType::List(re)) = (lt, rt)
    {
        let elem = if le == re { (**le).clone() } else { make_union(vec![(**le).clone(), (**re).clone()]) };
        return Some(TType::List(Box::new(elem)));
    }
    if let (TType::Tuple { elems: le, variadic: false }, TType::Tuple { elems: re, variadic: false }) = (lt, rt)
    {
        let mut combined = le.clone();
        combined.extend(re.iter().cloned());
        return Some(TType::Tuple { elems: combined, variadic: false });
    }
    None
}

fn check_mult(lt: &TType, rt: &TType) -> Option<TType>
{
    if lt == &TType::int() && rt == &TType::int() { return Some(TType::int()); }
    if is_num(lt) && is_num(rt) { return Some(TType::float()); }
    if (lt == &TType::str() && rt == &TType::int()) || (lt == &TType::int() && rt == &TType::str())
    {
        return Some(TType::str());
    }
    if (lt == &TType::bytes() && rt == &TType::int()) || (lt == &TType::int() && rt == &TType::bytes())
    {
        return Some(TType::bytes());
    }
    if matches!(lt, TType::List(_)) && rt == &TType::int() { return Some(lt.clone()); }
    if lt == &TType::int() && matches!(rt, TType::List(_)) { return Some(rt.clone()); }
    None
}

/// Type-check comparison chains (`==`, `!=`, `<`, `<=`, `>`, `>=`, `is`, `is not`, `in`, `not in`).
pub(crate) fn check_compare(
    left: &Expr,
    ops: &[CmpOp],
    comparators: &[Expr],
    expr: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    let mut prev_t = check_expr(left, ctx, None);
    for (op, comp) in ops.iter().zip(comparators.iter())
    {
        let comp_t = check_expr(comp, ctx, None);
        if matches!(op, CmpOp::Lt | CmpOp::LtE | CmpOp::Gt | CmpOp::GtE)
        {
            if let (Some(lr), Some(rr)) = (
                check_usable(&prev_t, expr, ctx, "compare"),
                check_usable(&comp_t, comp, ctx, "compare"),
            )
            {
                let (lw, rw) = (widen_literal(&lr), widen_literal(&rr));
                let same_prim = lw == rw && matches!(lw, TType::Primitive(p) if p != Primitive::None);
                if !((is_num(&lw) && is_num(&rw)) || same_prim)
                {
                    ctx.expr_error(
                        expr, "TY204",
                        format!("Cannot compare '{}' and '{}'", format_type(&lr), format_type(&rr)),
                    );
                }
            }
        }
        else if matches!(op, CmpOp::In | CmpOp::NotIn)
        {
            check_usable(&comp_t, comp, ctx, "check membership in");
        }
        prev_t = comp_t;
    }
    TType::bool()
}
