//! Operator-precedence expression parser for Tython.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_atom::{finish_postfix, parse_bracket_atom, parse_lambda, parse_leaf_atom};
use crate::syntax::_expr_logic::{
    finish_and, finish_comparison, finish_if_exp, finish_or, parse_named_expr, parse_not_chain,
};
use crate::syntax::_expr_ops::{
    finish_bin_prec, finish_power, match_cmp_op, parse_await, parse_unary_chain, peek_bin_op,
    peek_unary_op,
};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind, NodeId};
use crate::syntax::token::Token;

/// Parse a single expression from `tokens` (errors on empty or trailing tokens).
pub fn parse_expr(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Expr, Vec<Diagnostic>>
{
    parse_expr_at_depth(tokens, filename, next_id, 0)
}

pub(super) fn parse_expr_at_depth(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
    depth: usize,
) -> Result<Expr, Vec<Diagnostic>>
{
    if tokens.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Expected expression")]);
    }
    let mut c = TokCursor::with_depth(tokens, filename, next_id, "Unexpected end of expression", depth);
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
    if c.peek_opt().is_some_and(|t| t.is_ident("yield")) { return crate::syntax::_expr_coll::parse_yield_expr(&mut c); }
    let first = parse_tuple_item(&mut c)?;
    if !c.match_op(",")
    {
        if matches!(first.kind, ExprKind::Starred(_))
        {
            return Err(vec![Diagnostic::error(filename, first.span.line, first.span.col, "TY001", "Starred expression requires a tuple")]);
        }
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
        items.push(parse_tuple_item(&mut c)?);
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

fn parse_tuple_item(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_op("*")
    {
        let star_span = c.prev_span();
        let inner = parse_single_expr(c)?;
        let id = c.alloc();
        return Ok(Expr { id, span: star_span.to(inner.span), kind: ExprKind::Starred(Box::new(inner)) });
    }
    parse_single_expr(c)
}

pub(super) fn parse_single_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.peek_opt().is_some_and(Token::is_valid_ident)
        && c.tokens.get(c.pos + 1).is_some_and(|t| t.is_op(":="))
    {
        return parse_named_expr(c);
    }
    let expr = match c.peek_opt().map(|t| t.lexeme.as_str())
    {
        Some("(" | "[" | "{") => parse_bracket_atom(c)?,
        Some("lambda") => { let s = c.advance()?.span; return parse_lambda(c, s); }
        _ => parse_prefix_head(c)?,
    };
    if has_expr_tail(c, true) { return finish_expr_tail(c, expr, true); }
    Ok(expr)
}

pub(super) fn parse_disjunction(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let expr = if c.peek_opt().is_some_and(|t| matches!(t.lexeme.as_str(), "(" | "[" | "{"))
    {
        parse_bracket_atom(c)?
    }
    else { parse_prefix_head(c)? };
    if has_expr_tail(c, false) { return finish_expr_tail(c, expr, false); }
    Ok(expr)
}

fn parse_prefix_head(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_ident("not") { return parse_not_chain(c, c.prev_span()); }
    if peek_unary_op(c).is_some() { return parse_unary_chain(c); }
    if c.match_ident("await") { return parse_await(c, c.prev_span()); }
    parse_leaf_atom(c)
}

fn is_postfix_start(c: &TokCursor<'_>) -> bool
{
    c.peek_opt().is_some_and(|t| matches!(t.lexeme.as_str(), "." | "[" | "("))
}

fn has_infix_tail(c: &TokCursor<'_>, allow_if: bool) -> bool
{
    let Some(tok) = c.peek_opt() else { return false; };
    matches!(
        tok.lexeme.as_str(),
        "**" | "|" | "^" | "&" | "<<" | ">>" | "+" | "-" | "*" | "/" | "//" | "%" | "@"
            | "==" | "!=" | "<" | "<=" | ">" | ">=" | "is" | "in" | "and" | "or"
    ) || (allow_if && tok.is_ident("if"))
        || (tok.is_ident("not") && c.tokens.get(c.pos + 1).is_some_and(|t| t.is_ident("in")))
}

fn has_expr_tail(c: &TokCursor<'_>, allow_if: bool) -> bool
{
    is_postfix_start(c) || has_infix_tail(c, allow_if)
}

fn finish_expr_tail(c: &mut TokCursor<'_>, mut expr: Expr, allow_if: bool) -> Result<Expr, Vec<Diagnostic>>
{
    if is_postfix_start(c)
    {
        expr = finish_postfix(c, expr)?;
        if !has_infix_tail(c, allow_if) { return Ok(expr); }
    }
    finish_infix_tail(c, expr, allow_if)
}

fn finish_infix_tail(c: &mut TokCursor<'_>, mut expr: Expr, allow_if: bool) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_op("**") { expr = finish_power(c, expr)?; }
    if peek_bin_op(c).is_some() { expr = finish_bin_prec(c, expr, 1)?; }
    if let Some(op) = match_cmp_op(c) { expr = finish_comparison(c, expr, op)?; }
    if c.match_ident("and") { expr = finish_and(c, expr)?; }
    if c.match_ident("or") { expr = finish_or(c, expr)?; }
    if allow_if && c.match_ident("if") { expr = finish_if_exp(c, expr)?; }
    Ok(expr)
}
