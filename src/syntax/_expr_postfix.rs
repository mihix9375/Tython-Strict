//! Subscript slices, call arguments, and comprehension generator parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_coll::{parse_list_expr, parse_paren_expr};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Comprehension, Expr, ExprKind, SubscriptSlice};
use crate::syntax::expr_parser::{parse_disjunction, parse_single_expr};
use crate::syntax::token::TokenKind;

/// Parse subscript `[idx]` or `[lower:upper:step]` or tuple index `[a, b]`.
pub(super) fn parse_subscript_slice(c: &mut TokCursor<'_>) -> Result<SubscriptSlice, Vec<Diagnostic>>
{
    let first = parse_slice_part(c)?;
    if !c.match_op(",")
    {
        c.expect_op("]")?;
        return Ok(first);
    }
    let mut elems = vec![slice_to_expr(c, first)?];
    while !c.match_op("]")
    {
        let p = parse_slice_part(c)?;
        elems.push(slice_to_expr(c, p)?);
        if !c.match_op(",") { c.expect_op("]")?; break; }
    }
    let span = elems[0].span.to(elems[elems.len() - 1].span);
    let id = c.alloc();
    Ok(SubscriptSlice::Index(Box::new(Expr { id, span, kind: ExprKind::Tuple(elems) })))
}

fn parse_slice_part(c: &mut TokCursor<'_>) -> Result<SubscriptSlice, Vec<Diagnostic>>
{
    let lower = if c.peek()?.is_op(":") { None } else { Some(Box::new(parse_single_expr(c)?)) };
    if !c.match_op(":") { return Ok(SubscriptSlice::Index(lower.unwrap())); }
    let upper = if c.peek()?.is_op(":") || c.peek()?.is_op("]") || c.peek()?.is_op(",")
    {
        None
    }
    else { Some(Box::new(parse_single_expr(c)?)) };
    let step = if c.match_op(":") && !c.peek()?.is_op("]") && !c.peek()?.is_op(",")
    {
        Some(Box::new(parse_single_expr(c)?))
    }
    else { None };
    Ok(SubscriptSlice::Slice { lower, upper, step })
}

fn slice_to_expr(c: &mut TokCursor<'_>, s: SubscriptSlice) -> Result<Expr, Vec<Diagnostic>>
{
    match s
    {
        SubscriptSlice::Index(e) => Ok(*e),
        SubscriptSlice::Slice { .. } =>
        {
            Err(vec![c.err(c.peek()?, "Multi-dimensional slice tuple not supported")])
        }
    }
}

/// Parse call arguments `(arg, *args, kw=val, **kwargs)` or generator arg.
pub(super) fn parse_call_args(
    c: &mut TokCursor<'_>,
) -> Result<(Vec<Expr>, Vec<(Option<String>, Expr)>), Vec<Diagnostic>>
{
    let mut args = Vec::new();
    let mut keywords = Vec::new();
    while !c.match_op(")")
    {
        if c.match_op("**") { keywords.push((None, parse_single_expr(c)?)); }
        else if c.match_op("*")
        {
            let star_span = c.prev_span();
            let inner = parse_single_expr(c)?;
            let span = star_span.to(inner.span);
            let id = c.alloc();
            args.push(Expr { id, span, kind: ExprKind::Starred(Box::new(inner)) });
        }
        else
        {
            let e = parse_single_expr(c)?;
            if matches!(e.kind, ExprKind::Name(_)) && c.match_op("=")
            {
                let kw = match e.kind { ExprKind::Name(n) => n, _ => unreachable!() };
                keywords.push((Some(kw), parse_single_expr(c)?));
            }
            else if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
            {
                let gens = parse_comprehensions(c)?;
                let span = e.span.to(c.prev_span());
                let id = c.alloc();
                args.push(Expr { id, span, kind: ExprKind::GeneratorExp { elt: Box::new(e), generators: gens } });
            }
            else if !keywords.is_empty()
            {
                return Err(vec![c.err(c.peek()?, "Positional argument follows keyword argument")]);
            }
            else { args.push(e); }
        }
        if !c.match_op(",") { c.expect_op(")")?; break; }
    }
    Ok((args, keywords))
}

/// Parse one or more `for target in iter if ...` comprehension clauses.
pub(super) fn parse_comprehensions(c: &mut TokCursor<'_>) -> Result<Vec<Comprehension>, Vec<Diagnostic>>
{
    let mut gens = Vec::new();
    while matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
    {
        let is_async = c.match_ident("async");
        if !c.match_ident("for") { return Err(vec![c.err(c.peek()?, "Expected 'for' in comprehension")]); }
        let target = parse_comp_target(c)?;
        if !c.match_ident("in") { return Err(vec![c.err(c.peek()?, "Expected 'in' in comprehension")]); }
        let iter = parse_disjunction(c)?;
        let mut ifs = Vec::new();
        while c.match_ident("if") { ifs.push(parse_disjunction(c)?); }
        gens.push(Comprehension { target, iter, ifs, is_async });
    }
    Ok(gens)
}

fn parse_comp_target(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let first = parse_target_atom(c)?;
    if !c.match_op(",") { return Ok(first); }
    let start = first.span;
    let mut items = vec![first];
    while !matches!(c.peek_opt(), Some(t) if t.is_ident("in"))
    {
        items.push(parse_target_atom(c)?);
        if !c.match_op(",") { break; }
    }
    let span = start.to(c.prev_span());
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Tuple(items) })
}

fn parse_target_atom(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    if tok.is_op("(")
    {
        let s = c.advance()?.span;
        let k = parse_paren_expr(c)?;
        let id = c.alloc();
        return Ok(Expr { id, span: s.to(c.prev_span()), kind: k });
    }
    if tok.is_op("[")
    {
        let s = c.advance()?.span;
        let k = parse_list_expr(c)?;
        let id = c.alloc();
        return Ok(Expr { id, span: s.to(c.prev_span()), kind: k });
    }
    if matches!(&tok.kind, TokenKind::Ident(_)) && tok.is_valid_ident()
    {
        let t = c.advance()?;
        let id = c.alloc();
        return Ok(Expr { id, span: t.span, kind: ExprKind::Name(t.lexeme.clone()) });
    }
    Err(vec![c.err(tok, format!("Invalid comprehension target '{}'", tok.lexeme))])
}
