//! Recursive-descent parser for Python 3.12 `match` / `case` patterns.

use crate::diagnostics::Diagnostic;
use crate::syntax::_pat_atom::{parse_ident_or_class, parse_mapping_pattern, parse_value_expr};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, NodeId, Pattern, PatternKind, SingletonVal};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::token::{find_top_level_op, Token, TokenKind};

/// Parse `case <pattern> [if <guard>]` (header tokens starting with `case`, without trailing `:`).
pub fn parse_case_header(
    header: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<(Pattern, Option<Expr>), Vec<Diagnostic>>
{
    if header.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, header[0].span.line, header[0].span.col, "TY001", "Expected pattern in case clause")]);
    }
    let rest = &header[1..];
    let (pat_toks, guard) = if let Some(if_idx) = find_top_level_op(rest, &["if"], 0)
    {
        if if_idx == 0 || if_idx + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, rest[if_idx].span.line, rest[if_idx].span.col, "TY001", "Invalid guard in case clause")]);
        }
        (&rest[..if_idx], Some(parse_expr(&rest[if_idx + 1..], filename, next_id)?))
    }
    else { (rest, None) };

    let mut c = TokCursor::new(pat_toks, filename, next_id, "Unexpected end of pattern");
    let first = parse_as_pattern(&mut c)?;
    let pat = if c.match_op(",")
    {
        let start = first.span;
        let mut items = vec![first];
        while !c.at_end()
        {
            items.push(parse_seq_item(&mut c)?);
            if !c.match_op(",") { break; }
        }
        let id = c.alloc();
        Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchSequence(items) }
    }
    else { first };

    if !c.at_end()
    {
        let tok = c.peek()?;
        return Err(vec![c.err(tok, format!("Unexpected token '{}' in pattern", tok.lexeme))]);
    }
    Ok((pat, guard))
}

pub(super) fn parse_as_pattern(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let pat = parse_or_pattern(c)?;
    if c.match_ident("as")
    {
        let name_tok = c.peek()?;
        if !name_tok.is_valid_ident() || name_tok.lexeme == "_"
        {
            return Err(vec![c.err(name_tok, "Invalid 'as' target name in pattern")]);
        }
        let name = c.advance()?.lexeme.clone();
        let span = pat.span.to(c.prev_span());
        let id = c.alloc();
        return Ok(Pattern { id, span, kind: PatternKind::MatchAs { pattern: Some(Box::new(pat)), name: Some(name) } });
    }
    Ok(pat)
}

fn parse_or_pattern(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let mut pats = vec![parse_closed_pattern(c)?];
    while c.match_op("|") { pats.push(parse_closed_pattern(c)?); }
    if pats.len() == 1 { return Ok(pats.remove(0)); }
    let span = pats[0].span.to(pats[pats.len() - 1].span);
    let id = c.alloc();
    Ok(Pattern { id, span, kind: PatternKind::MatchOr(pats) })
}

fn parse_seq_item(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    if c.match_op("*")
    {
        let start = c.prev_span();
        let tok = c.peek()?;
        if !tok.is_valid_ident() { return Err(vec![c.err(tok, "Expected name after '*' in pattern")]); }
        let name = c.advance()?.lexeme.clone();
        let id = c.alloc();
        return Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchStar(if name == "_" { None } else { Some(name) }) });
    }
    parse_as_pattern(c)
}

fn parse_closed_pattern(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    let start = tok.span;
    if tok.is_op("(")
    {
        c.advance()?;
        if c.match_op(")")
        {
            let id = c.alloc();
            return Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchSequence(Vec::new()) });
        }
        let first = parse_seq_item(c)?;
        if c.match_op(",")
        {
            let mut items = vec![first];
            while !c.match_op(")")
            {
                items.push(parse_seq_item(c)?);
                if !c.match_op(",") { c.expect_op(")")?; break; }
            }
            let id = c.alloc();
            return Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchSequence(items) });
        }
        c.expect_op(")")?;
        return Ok(first);
    }
    if tok.is_op("[")
    {
        c.advance()?;
        let items = c.delimited("]", parse_seq_item)?;
        let id = c.alloc();
        return Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchSequence(items) });
    }
    if tok.is_op("{") { return parse_mapping_pattern(c); }
    if tok.is_ident("None") || tok.is_ident("True") || tok.is_ident("False")
    {
        let s = c.advance()?.lexeme.clone();
        let val = match s.as_str() { "None" => SingletonVal::None, "True" => SingletonVal::Bool(true), _ => SingletonVal::Bool(false) };
        let id = c.alloc();
        return Ok(Pattern { id, span: start, kind: PatternKind::MatchSingleton(val) });
    }
    if tok.is_op("-") || matches!(tok.kind, TokenKind::Int(_) | TokenKind::Float(_) | TokenKind::Str { is_fstring: false, .. } | TokenKind::Bytes(_))
    {
        let expr = parse_value_expr(c)?;
        let id = c.alloc();
        return Ok(Pattern { id, span: expr.span, kind: PatternKind::MatchValue(Box::new(expr)) });
    }
    if tok.is_valid_ident() { return parse_ident_or_class(c, start); }
    Err(vec![c.err(tok, format!("Unexpected token '{}' in pattern", tok.lexeme))])
}
