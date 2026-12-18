//! Recursive-descent operator-precedence expression parser for Tython.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_atom::parse_lambda;
use crate::syntax::_expr_ops::{match_cmp_op, parse_bin_level};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{BoolOpKind, Expr, ExprKind, NodeId, UnaryOp};
use crate::syntax::token::Token;

/// Parse a single expression from `tokens` (errors on empty or trailing tokens).
pub fn parse_expr(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Expr, Vec<Diagnostic>>
{
    if tokens.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Expected expression")]);
    }
    let mut c = TokCursor::new(tokens, filename, next_id, "Unexpected end of expression");
    let expr = parse_single_expr(&mut c)?;
    if !c.at_end()
    {
        let tok = c.peek()?;
        return Err(vec![c.err(tok, format!("Unexpected token '{}' in expression", tok.lexeme))]);
    }
    Ok(expr)
}

/// Parse an expression or unparenthesized comma-separated tuple from `tokens`.
pub fn parse_expr_or_tuple(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Expr, Vec<Diagnostic>>
{
    if tokens.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Expected expression")]);
    }
    let mut c = TokCursor::new(tokens, filename, next_id, "Unexpected end of expression");
    let first = parse_single_expr(&mut c)?;
    if !c.match_op(",")
    {
        if !c.at_end()
        {
            let tok = c.peek()?;
            return Err(vec![c.err(tok, format!("Unexpected token '{}' in expression", tok.lexeme))]);
        }
        return Ok(first);
    }
    let start = first.span;
    let mut items = vec![first];
    while !c.at_end()
    {
        items.push(parse_single_expr(&mut c)?);
        if !c.match_op(",") { break; }
    }
    if !c.at_end()
    {
        let tok = c.peek()?;
        return Err(vec![c.err(tok, format!("Unexpected token '{}' in tuple expression", tok.lexeme))]);
    }
    let span = start.to(c.prev_span());
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Tuple(items) })
}

pub(super) fn parse_single_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_ident("lambda") { return parse_lambda(c, c.prev_span()); }
    parse_if_exp(c)
}

fn parse_if_exp(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let body = parse_disjunction(c)?;
    if !c.match_ident("if") { return Ok(body); }
    let test = parse_disjunction(c)?;
    if !c.match_ident("else")
    {
        return Err(vec![c.err(c.peek()?, "Expected 'else' in conditional expression")]);
    }
    let orelse = parse_single_expr(c)?;
    let span = body.span.to(orelse.span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::IfExp { test: Box::new(test), body: Box::new(body), orelse: Box::new(orelse) } })
}

pub(super) fn parse_disjunction(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let mut vals = vec![parse_conjunction(c)?];
    while c.match_ident("or") { vals.push(parse_conjunction(c)?); }
    if vals.len() == 1 { return Ok(vals.remove(0)); }
    let span = vals[0].span.to(vals[vals.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::BoolOp { op: BoolOpKind::Or, values: vals } })
}

fn parse_conjunction(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let mut vals = vec![parse_inversion(c)?];
    while c.match_ident("and") { vals.push(parse_inversion(c)?); }
    if vals.len() == 1 { return Ok(vals.remove(0)); }
    let span = vals[0].span.to(vals[vals.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::BoolOp { op: BoolOpKind::And, values: vals } })
}

fn parse_inversion(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_ident("not")
    {
        let start = c.prev_span();
        let operand = Box::new(parse_inversion(c)?);
        let span = start.to(operand.span);
        let id = c.alloc();
        return Ok(Expr { id, span, kind: ExprKind::Unary { op: UnaryOp::Not, operand } });
    }
    parse_comparison(c)
}

fn parse_comparison(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let left = parse_bin_level(c, 0)?;
    let mut ops = Vec::new();
    let mut comparators = Vec::new();
    while let Some(op) = match_cmp_op(c)
    {
        ops.push(op);
        comparators.push(parse_bin_level(c, 0)?);
    }
    if ops.is_empty() { return Ok(left); }
    let span = left.span.to(comparators[comparators.len() - 1].span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Compare { left: Box::new(left), ops, comparators } })
}
