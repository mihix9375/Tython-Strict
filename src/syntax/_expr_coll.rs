//! Collection literal parsers (tuples, lists, sets, dicts, comprehensions).

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_postfix::parse_comprehensions;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::expr_parser::parse_single_expr;

/// Parse `(...)`: empty tuple, grouped expr, tuple, or generator expression.
pub(super) fn parse_paren_expr(c: &mut TokCursor<'_>) -> Result<ExprKind, Vec<Diagnostic>>
{
    let span = c.prev_span();
    let mut g = c.guard_depth(span)?;
    let c = &mut *g;
    if c.match_op(")") { return Ok(ExprKind::Tuple(Vec::new())); }
    if c.peek_opt().is_some_and(|t| t.is_ident("yield"))
    {
        let mut y = parse_yield_expr(c)?;
        c.expect_op(")")?;
        return Ok(std::mem::replace(&mut y.kind, ExprKind::NoneLit));
    }
    let mut first = if c.match_op("*") { parse_starred(c)? } else { parse_single_expr(c)? };
    if c.match_op(")") { return Ok(std::mem::replace(&mut first.kind, ExprKind::NoneLit)); }
    finish_paren_tail(c, first)
}

fn finish_paren_tail(c: &mut TokCursor<'_>, first: Expr) -> Result<ExprKind, Vec<Diagnostic>>
{
    if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
    {
        let gens = parse_comprehensions(c)?;
        c.expect_op(")")?;
        return Ok(ExprKind::GeneratorExp { elt: Box::new(first), generators: gens });
    }
    if c.match_op(",")
    {
        let mut items = vec![first];
        while !c.match_op(")")
        {
            items.push(parse_star_or_expr(c)?);
            if !c.match_op(",") { c.expect_op(")")?; break; }
        }
        return Ok(ExprKind::Tuple(items));
    }
    c.expect_op(")")?;
    let mut e = first;
    Ok(std::mem::replace(&mut e.kind, ExprKind::NoneLit))
}

/// Parse `[...]`: list literal or list comprehension.
pub(super) fn parse_list_expr(c: &mut TokCursor<'_>) -> Result<ExprKind, Vec<Diagnostic>>
{
    let span = c.prev_span();
    let mut g = c.guard_depth(span)?;
    let c = &mut *g;
    if c.match_op("]") { return Ok(ExprKind::List(Vec::new())); }
    let first = if c.match_op("*") { parse_starred(c)? } else { parse_single_expr(c)? };
    if c.match_op("]") { return Ok(ExprKind::List(vec![first])); }
    finish_list_tail(c, first)
}

fn finish_list_tail(c: &mut TokCursor<'_>, first: Expr) -> Result<ExprKind, Vec<Diagnostic>>
{
    if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
    {
        let gens = parse_comprehensions(c)?;
        c.expect_op("]")?;
        return Ok(ExprKind::ListComp { elt: Box::new(first), generators: gens });
    }
    let mut items = vec![first];
    while c.match_op(",")
    {
        if c.match_op("]") { return Ok(ExprKind::List(items)); }
        items.push(parse_star_or_expr(c)?);
    }
    c.expect_op("]")?;
    Ok(ExprKind::List(items))
}

/// Parse `{...}`: empty dict, dict literal, dict comprehension, set, or set comprehension.
pub(super) fn parse_brace_expr(c: &mut TokCursor<'_>) -> Result<ExprKind, Vec<Diagnostic>>
{
    let span = c.prev_span();
    let mut g = c.guard_depth(span)?;
    if g.match_op("}") { return Ok(ExprKind::Dict(Vec::new())); }
    if g.match_op("**")
    {
        let val = parse_single_expr(&mut g)?;
        return finish_dict_items(&mut g, vec![(None, val)]);
    }
    let first = if g.match_op("*") { parse_starred(&mut g)? } else { parse_single_expr(&mut g)? };
    if g.match_op(":") { return parse_dict_after_colon(&mut g, first); }
    finish_set_tail(&mut g, first)
}

fn parse_dict_after_colon(c: &mut TokCursor<'_>, first: Expr) -> Result<ExprKind, Vec<Diagnostic>>
{
    let val = parse_single_expr(c)?;
    if c.match_op("}") { return Ok(ExprKind::Dict(vec![(Some(first), val)])); }
    if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
    {
        let gens = parse_comprehensions(c)?;
        c.expect_op("}")?;
        return Ok(ExprKind::DictComp { key: Box::new(first), value: Box::new(val), generators: gens });
    }
    finish_dict_items(c, vec![(Some(first), val)])
}

fn finish_set_tail(c: &mut TokCursor<'_>, first: Expr) -> Result<ExprKind, Vec<Diagnostic>>
{
    if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
    {
        let gens = parse_comprehensions(c)?;
        c.expect_op("}")?;
        return Ok(ExprKind::SetComp { elt: Box::new(first), generators: gens });
    }
    let mut items = vec![first];
    while c.match_op(",")
    {
        if c.match_op("}") { return Ok(ExprKind::Set(items)); }
        items.push(parse_star_or_expr(c)?);
    }
    c.expect_op("}")?;
    Ok(ExprKind::Set(items))
}

fn finish_dict_items(
    c: &mut TokCursor<'_>,
    mut entries: Vec<(Option<Expr>, Expr)>,
) -> Result<ExprKind, Vec<Diagnostic>>
{
    while c.match_op(",")
    {
        if c.match_op("}") { return Ok(ExprKind::Dict(entries)); }
        if c.match_op("**") { entries.push((None, parse_single_expr(c)?)); }
        else
        {
            let k = parse_single_expr(c)?;
            c.expect_op(":")?;
            let v = parse_single_expr(c)?;
            entries.push((Some(k), v));
        }
    }
    c.expect_op("}")?;
    Ok(ExprKind::Dict(entries))
}

fn parse_starred(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let s = c.prev_span();
    let inner = parse_single_expr(c)?;
    let span = s.to(inner.span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Starred(Box::new(inner)) })
}

/// Parse `yield`, `yield expr`, `yield a, b`, or `yield from expr` at RHS / parenthesized position.
pub(super) fn parse_yield_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let start = c.advance()?.span;
    if c.at_end() || c.peek_opt().is_some_and(|t| t.is_op(")")) { return Ok(Expr { id: c.alloc(), span: start, kind: ExprKind::Yield(None) }); }
    if c.match_ident("from")
    {
        let sub = parse_single_expr(c)?;
        return Ok(Expr { id: c.alloc(), span: start.to(sub.span), kind: ExprKind::YieldFrom(Box::new(sub)) });
    }
    let first = parse_star_or_expr(c)?;
    let val = if c.match_op(",")
    {
        let mut items = vec![first];
        while !c.at_end() && !c.peek_opt().is_some_and(|t| t.is_op(")")) { items.push(parse_star_or_expr(c)?); if !c.match_op(",") { break; } }
        let span = items[0].span.to(c.prev_span());
        Expr { id: c.alloc(), span, kind: ExprKind::Tuple(items) }
    }
    else { first };
    Ok(Expr { id: c.alloc(), span: start.to(val.span), kind: ExprKind::Yield(Some(Box::new(val))) })
}

fn parse_star_or_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_op("*") { return parse_starred(c); }
    parse_single_expr(c)
}
