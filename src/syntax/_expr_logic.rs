//! Boolean (`and`, `or`, `not`), chained comparison, and ternary (`if ... else`) helpers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_ops::{match_cmp_op, parse_bin_prec};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{BoolOpKind, CmpOp, Expr, ExprKind, UnaryOp};
use crate::syntax::expr_parser::{parse_disjunction, parse_single_expr};
use crate::syntax::token::Span;

pub(super) fn parse_named_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let name_tok = c.advance()?;
    let start = name_tok.span;
    let target = name_tok.lexeme.clone();
    c.expect_op(":=")?;
    let mut g = c.guard_depth(start)?;
    let value = Box::new(parse_single_expr(&mut g)?);
    let span = start.to(value.span);
    let id = g.alloc();
    Ok(Expr { id, span, kind: ExprKind::NamedExpr { target, value } })
}

pub(super) fn finish_if_exp(c: &mut TokCursor<'_>, body: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    let if_span = c.prev_span();
    let mut g = c.guard_depth(if_span)?;
    let test = parse_disjunction(&mut g)?;
    if !g.match_ident("else")
    {
        return Err(vec![g.err(g.peek()?, "Expected 'else' in conditional expression")]);
    }
    let orelse = parse_single_expr(&mut g)?;
    let span = body.span.to(orelse.span);
    let id = g.alloc();
    Ok(Expr { id, span, kind: ExprKind::IfExp { test: Box::new(test), body: Box::new(body), orelse: Box::new(orelse) } })
}

pub(super) fn finish_and(c: &mut TokCursor<'_>, first: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    let mut vals = vec![first, parse_inversion(c)?];
    while c.match_ident("and") { vals.push(parse_inversion(c)?); }
    let span = vals[0].span.to(vals[vals.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::BoolOp { op: BoolOpKind::And, values: vals } })
}

pub(super) fn finish_or(c: &mut TokCursor<'_>, first: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    let mut vals = vec![first];
    loop
    {
        let mut rhs = parse_inversion(c)?;
        if c.match_ident("and") { rhs = finish_and(c, rhs)?; }
        vals.push(rhs);
        if !c.match_ident("or") { break; }
    }
    let span = vals[0].span.to(vals[vals.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::BoolOp { op: BoolOpKind::Or, values: vals } })
}

fn parse_inversion(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_ident("not") { return parse_not_chain(c, c.prev_span()); }
    let left = parse_bin_prec(c, 1)?;
    let Some(first_op) = match_cmp_op(c) else { return Ok(left); };
    finish_comparison(c, left, first_op)
}

pub(super) fn parse_not_chain(c: &mut TokCursor<'_>, first_span: Span) -> Result<Expr, Vec<Diagnostic>>
{
    let mut starts = vec![first_span];
    while c.match_ident("not") { starts.push(c.prev_span()); }
    let left = parse_bin_prec(c, 1)?;
    let mut expr = if let Some(op) = match_cmp_op(c) { finish_comparison(c, left, op)? } else { left };
    for start in starts.into_iter().rev()
    {
        let span = start.to(expr.span);
        let id = c.alloc();
        expr = Expr { id, span, kind: ExprKind::Unary { op: UnaryOp::Not, operand: Box::new(expr) } };
    }
    Ok(expr)
}

pub(super) fn finish_comparison(
    c: &mut TokCursor<'_>,
    left: Expr,
    first_op: CmpOp,
) -> Result<Expr, Vec<Diagnostic>>
{
    let mut ops = vec![first_op];
    let mut comparators = vec![parse_bin_prec(c, 1)?];
    while let Some(op) = match_cmp_op(c)
    {
        ops.push(op);
        comparators.push(parse_bin_prec(c, 1)?);
    }
    let span = left.span.to(comparators[comparators.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Compare { left: Box::new(left), ops, comparators } })
}
