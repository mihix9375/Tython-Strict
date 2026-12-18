//! Collection literal parsers (tuples, lists, sets, dicts, comprehensions).

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_postfix::parse_comprehensions;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::expr_parser::parse_single_expr;

/// Parse `(...)`: empty tuple, grouped expr, tuple, or generator expression.
pub(super) fn parse_paren_expr(c: &mut TokCursor<'_>) -> Result<ExprKind, Vec<Diagnostic>>
{
    if c.match_op(")") { return Ok(ExprKind::Tuple(Vec::new())); }
    let first = parse_star_or_expr(c)?;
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
    Ok(first.kind)
}

/// Parse `[...]`: list literal or list comprehension.
pub(super) fn parse_list_expr(c: &mut TokCursor<'_>) -> Result<ExprKind, Vec<Diagnostic>>
{
    if c.match_op("]") { return Ok(ExprKind::List(Vec::new())); }
    let first = parse_star_or_expr(c)?;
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
    if c.match_op("}") { return Ok(ExprKind::Dict(Vec::new())); }
    if c.match_op("**")
    {
        let val = parse_single_expr(c)?;
        return finish_dict_items(c, vec![(None, val)]);
    }
    let first = parse_star_or_expr(c)?;
    if c.match_op(":")
    {
        let val = parse_single_expr(c)?;
        if matches!(c.peek_opt(), Some(t) if t.is_ident("for") || t.is_ident("async"))
        {
            let gens = parse_comprehensions(c)?;
            c.expect_op("}")?;
            return Ok(ExprKind::DictComp { key: Box::new(first), value: Box::new(val), generators: gens });
        }
        return finish_dict_items(c, vec![(Some(first), val)]);
    }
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
        if c.match_op("**")
        {
            entries.push((None, parse_single_expr(c)?));
        }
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

fn parse_star_or_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    if c.match_op("*")
    {
        let s = c.prev_span();
        let inner = parse_single_expr(c)?;
        let span = s.to(inner.span);
        let id = c.alloc();
        return Ok(Expr { id, span, kind: ExprKind::Starred(Box::new(inner)) });
    }
    parse_single_expr(c)
}
