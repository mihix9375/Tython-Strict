//! Binary (iterative Pratt), unary (iterative), power, and comparison operator parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_atom::{finish_postfix, parse_atom, parse_primary};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{BinOp, CmpOp, Expr, ExprKind, UnaryOp};
use crate::syntax::token::Span;

/// Match a Python comparison operator (`==`, `!=`, `<`, `<=`, `>`, `>=`, `is`, `is not`, `in`, `not in`).
pub(super) fn match_cmp_op(c: &mut TokCursor<'_>) -> Option<CmpOp>
{
    let tok = c.peek_opt()?;
    let op = match tok.lexeme.as_str()
    {
        "==" => CmpOp::Eq,
        "!=" => CmpOp::NotEq,
        "<" => CmpOp::Lt,
        "<=" => CmpOp::LtE,
        ">" => CmpOp::Gt,
        ">=" => CmpOp::GtE,
        "in" => CmpOp::In,
        "is" =>
        {
            c.pos += 1;
            return Some(if c.match_ident("not") { CmpOp::IsNot } else { CmpOp::Is });
        }
        "not" if c.tokens.get(c.pos + 1).is_some_and(|t| t.is_ident("in")) =>
        {
            c.pos += 2;
            return Some(CmpOp::NotIn);
        }
        _ => return None,
    };
    c.pos += 1;
    Some(op)
}

pub(super) fn peek_bin_op(c: &TokCursor<'_>) -> Option<(BinOp, u8)>
{
    let lex = c.peek_opt()?.lexeme.as_str();
    let pair = match lex
    {
        "|" => (BinOp::BitOr, 1),
        "^" => (BinOp::BitXor, 2),
        "&" => (BinOp::BitAnd, 3),
        "<<" => (BinOp::LShift, 4),
        ">>" => (BinOp::RShift, 4),
        "+" => (BinOp::Add, 5),
        "-" => (BinOp::Sub, 5),
        "*" => (BinOp::Mult, 6),
        "/" => (BinOp::Div, 6),
        "//" => (BinOp::FloorDiv, 6),
        "%" => (BinOp::Mod, 6),
        "@" => (BinOp::MatMult, 6),
        _ => return None,
    };
    Some(pair)
}

/// Parse binary operators of precedence `>= min_prec` using a single-frame iterative Pratt loop.
pub(super) fn parse_bin_prec(c: &mut TokCursor<'_>, min_prec: u8) -> Result<Expr, Vec<Diagnostic>>
{
    let lhs = parse_factor(c)?;
    if peek_bin_op(c).is_none_or(|(_, prec)| prec < min_prec) { return Ok(lhs); }
    finish_bin_prec(c, lhs, min_prec)
}

pub(super) fn finish_bin_prec(
    c: &mut TokCursor<'_>,
    mut lhs: Expr,
    min_prec: u8,
) -> Result<Expr, Vec<Diagnostic>>
{
    let mut stack: Vec<(Expr, BinOp, u8)> = Vec::new();
    loop
    {
        let next = peek_bin_op(c).filter(|&(_, prec)| prec >= min_prec);
        let next_prec = next.map_or(0, |(_, p)| p);
        while let Some(&(_, _, top_prec)) = stack.last()
        {
            if top_prec < next_prec { break; }
            let (prev, op, _) = stack.pop().unwrap();
            let span = prev.span.to(lhs.span);
            let id = c.alloc();
            lhs = Expr { id, span, kind: ExprKind::Binary { op, left: Box::new(prev), right: Box::new(lhs) } };
        }
        let Some((op, prec)) = next else { break; };
        c.pos += 1;
        stack.push((lhs, op, prec));
        lhs = parse_factor(c)?;
    }
    Ok(lhs)
}

pub(super) fn peek_unary_op(c: &TokCursor<'_>) -> Option<UnaryOp>
{
    match c.peek_opt()?.lexeme.as_str()
    {
        "+" => Some(UnaryOp::Pos),
        "-" => Some(UnaryOp::Neg),
        "~" => Some(UnaryOp::BitNot),
        _ => None,
    }
}

pub(super) fn parse_factor(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if peek_unary_op(c).is_some() { return parse_unary_chain(c); }
    parse_power(c)
}

pub(super) fn parse_unary_chain(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let mut ops: Vec<(UnaryOp, Span)> = Vec::new();
    while let Some(op) = peek_unary_op(c)
    {
        let start = c.advance()?.span;
        ops.push((op, start));
    }
    let mut expr = parse_power(c)?;
    for (op, start) in ops.into_iter().rev()
    {
        let span = start.to(expr.span);
        let id = c.alloc();
        expr = Expr { id, span, kind: ExprKind::Unary { op, operand: Box::new(expr) } };
    }
    Ok(expr)
}

pub(super) fn parse_await(c: &mut TokCursor<'_>, start: Span) -> Result<Expr, Vec<Diagnostic>>
{
    let inner = Box::new(parse_primary(c)?);
    let span = start.to(inner.span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Await(inner) })
}

pub(super) fn finish_power(c: &mut TokCursor<'_>, base: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    let op_span = c.prev_span();
    let mut g = c.guard_depth(op_span)?;
    let exp = parse_factor(&mut g)?;
    let span = base.span.to(exp.span);
    let id = g.alloc();
    Ok(Expr { id, span, kind: ExprKind::Binary { op: BinOp::Pow, left: Box::new(base), right: Box::new(exp) } })
}

fn parse_power(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let mut base = if c.match_ident("await") { parse_await(c, c.prev_span())? }
    else
    {
        let a = parse_atom(c)?;
        if c.peek_opt().is_some_and(|t| matches!(t.lexeme.as_str(), "." | "[" | "("))
        {
            finish_postfix(c, a)?
        }
        else { a }
    };
    if c.match_op("**") { base = finish_power(c, base)?; }
    Ok(base)
}
