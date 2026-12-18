//! Binary, unary, power, and comparison operator helpers for expression parsing.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_atom::parse_primary;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{BinOp, CmpOp, Expr, ExprKind, UnaryOp};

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

/// Parse binary operator levels 0 (`|`) through 5 (`*`, `/`, `//`, `%`, `@`).
pub(super) fn parse_bin_level(c: &mut TokCursor<'_>, level: usize) -> Result<Expr, Vec<Diagnostic>>
{
    if level >= 6 { return parse_factor(c); }
    let mut left = parse_bin_level(c, level + 1)?;
    while let Some(op) = match_bin_op(c, level)
    {
        let right = parse_bin_level(c, level + 1)?;
        let span = left.span.to(right.span);
        let id = c.alloc();
        left = Expr { id, span, kind: ExprKind::Binary { op, left: Box::new(left), right: Box::new(right) } };
    }
    Ok(left)
}

fn match_bin_op(c: &mut TokCursor<'_>, level: usize) -> Option<BinOp>
{
    let lex = c.peek_opt()?.lexeme.as_str();
    let op = match (level, lex)
    {
        (0, "|") => BinOp::BitOr,
        (1, "^") => BinOp::BitXor,
        (2, "&") => BinOp::BitAnd,
        (3, "<<") => BinOp::LShift,
        (3, ">>") => BinOp::RShift,
        (4, "+") => BinOp::Add,
        (4, "-") => BinOp::Sub,
        (5, "*") => BinOp::Mult,
        (5, "/") => BinOp::Div,
        (5, "//") => BinOp::FloorDiv,
        (5, "%") => BinOp::Mod,
        (5, "@") => BinOp::MatMult,
        _ => return None,
    };
    c.pos += 1;
    Some(op)
}

fn parse_factor(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if let Some(tok) = c.peek_opt()
    {
        let unary = match tok.lexeme.as_str()
        {
            "+" => Some(UnaryOp::Pos),
            "-" => Some(UnaryOp::Neg),
            "~" => Some(UnaryOp::BitNot),
            _ => None,
        };
        if let Some(op) = unary
        {
            let start = c.advance()?.span;
            let operand = Box::new(parse_factor(c)?);
            let span = start.to(operand.span);
            let id = c.alloc();
            return Ok(Expr { id, span, kind: ExprKind::Unary { op, operand } });
        }
    }
    parse_power(c)
}

fn parse_power(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let base = parse_await_primary(c)?;
    if c.match_op("**")
    {
        let exp = parse_factor(c)?;
        let span = base.span.to(exp.span);
        let id = c.alloc();
        return Ok(Expr { id, span, kind: ExprKind::Binary { op: BinOp::Pow, left: Box::new(base), right: Box::new(exp) } });
    }
    Ok(base)
}

fn parse_await_primary(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_ident("await")
    {
        let start = c.prev_span();
        let inner = Box::new(parse_primary(c)?);
        let span = start.to(inner.span);
        let id = c.alloc();
        return Ok(Expr { id, span, kind: ExprKind::Await(inner) });
    }
    parse_primary(c)
}
