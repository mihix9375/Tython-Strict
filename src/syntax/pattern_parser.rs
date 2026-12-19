//! Recursive-descent parser for Python 3.12 `match` / `case` patterns.

use crate::diagnostics::Diagnostic;
use crate::syntax::_pat_atom::{parse_ident_or_class, parse_mapping_pattern, parse_value_expr};
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, NodeId, Pattern, PatternKind, SingletonVal};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::token::{find_top_level_op, Span, Token, TokenKind};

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
    let first = parse_seq_item(&mut c)?;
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
    else if matches!(first.kind, PatternKind::MatchStar(_))
    {
        return Err(vec![Diagnostic::error(filename, first.span.line, first.span.col, "TY001", "Starred pattern requires a sequence")]);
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
    let mut pat = parse_closed_pattern(c)?;
    if c.match_op("|") { pat = finish_or_pattern(c, pat)?; }
    if c.match_ident("as") { pat = finish_as_pattern(c, pat)?; }
    Ok(pat)
}

fn finish_or_pattern(c: &mut TokCursor<'_>, first: Pattern) -> Result<Pattern, Vec<Diagnostic>>
{
    let mut pats = vec![first, parse_closed_pattern(c)?];
    while c.match_op("|") { pats.push(parse_closed_pattern(c)?); }
    let span = pats[0].span.to(pats[pats.len() - 1].span);
    let id = c.alloc();
    Ok(Pattern { id, span, kind: PatternKind::MatchOr(pats) })
}

fn finish_as_pattern(c: &mut TokCursor<'_>, pat: Pattern) -> Result<Pattern, Vec<Diagnostic>>
{
    let name_tok = c.peek()?;
    if !name_tok.is_valid_ident() || name_tok.lexeme == "_"
    {
        return Err(vec![c.err(name_tok, "Invalid 'as' target name in pattern")]);
    }
    let name = c.advance()?.lexeme.clone();
    let span = pat.span.to(c.prev_span());
    let id = c.alloc();
    Ok(Pattern { id, span, kind: PatternKind::MatchAs { pattern: Some(Box::new(pat)), name: Some(name) } })
}

fn parse_star_item(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let start = c.prev_span();
    let tok = c.peek()?;
    if !tok.is_valid_ident() { return Err(vec![c.err(tok, "Expected name after '*' in pattern")]); }
    let name = c.advance()?.lexeme.clone();
    let id = c.alloc();
    Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchStar(if name == "_" { None } else { Some(name) }) })
}

fn parse_seq_item(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    if c.match_op("*") { return parse_star_item(c); }
    parse_as_pattern(c)
}

fn parse_closed_pattern(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    let start = tok.span;
    if tok.is_op("(") { c.advance()?; return parse_paren_pattern(c, start); }
    if tok.is_op("[") { c.advance()?; return parse_bracket_pattern(c, start); }
    if tok.is_op("{") { return parse_mapping_pattern(c); }
    if tok.is_valid_ident() && !matches!(tok.lexeme.as_str(), "None" | "True" | "False")
    {
        return parse_ident_or_class(c, start);
    }
    parse_closed_leaf(c, start)
}

fn parse_paren_pattern(c: &mut TokCursor<'_>, start: Span) -> Result<Pattern, Vec<Diagnostic>>
{
    let mut g = c.guard_depth(start)?;
    if g.match_op(")")
    {
        let id = g.alloc();
        return Ok(Pattern { id, span: start.to(g.prev_span()), kind: PatternKind::MatchSequence(Vec::new()) });
    }
    let first = if g.match_op("*") { parse_star_item(&mut g)? } else { parse_as_pattern(&mut g)? };
    if g.match_op(",")
    {
        let mut items = vec![first];
        while !g.match_op(")")
        {
            items.push(parse_seq_item(&mut g)?);
            if !g.match_op(",") { g.expect_op(")")?; break; }
        }
        let id = g.alloc();
        return Ok(Pattern { id, span: start.to(g.prev_span()), kind: PatternKind::MatchSequence(items) });
    }
    g.expect_op(")")?;
    Ok(first)
}

fn parse_bracket_pattern(c: &mut TokCursor<'_>, start: Span) -> Result<Pattern, Vec<Diagnostic>>
{
    let mut g = c.guard_depth(start)?;
    let mut items = Vec::new();
    while !g.match_op("]")
    {
        items.push(if g.match_op("*") { parse_star_item(&mut g)? } else { parse_as_pattern(&mut g)? });
        if !g.match_op(",") { g.expect_op("]")?; break; }
    }
    let id = g.alloc();
    Ok(Pattern { id, span: start.to(g.prev_span()), kind: PatternKind::MatchSequence(items) })
}

fn parse_closed_leaf(c: &mut TokCursor<'_>, start: Span) -> Result<Pattern, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    if tok.is_ident("None") || tok.is_ident("True") || tok.is_ident("False")
    {
        let s = c.advance()?.lexeme.clone();
        let val = match s.as_str() { "None" => SingletonVal::None, "True" => SingletonVal::Bool(true), _ => SingletonVal::Bool(false) };
        let id = c.alloc();
        return Ok(Pattern { id, span: start, kind: PatternKind::MatchSingleton(val) });
    }
    if tok.is_op("-") || matches!(tok.kind, TokenKind::Int(_) | TokenKind::Float(_) | TokenKind::Str { is_fstring: false, .. } | TokenKind::RawPyStr(_) | TokenKind::Bytes(_))
    {
        let expr = parse_value_expr(c)?;
        let id = c.alloc();
        return Ok(Pattern { id, span: expr.span, kind: PatternKind::MatchValue(Box::new(expr)) });
    }
    if tok.is_valid_ident() { return parse_ident_or_class(c, start); }
    Err(vec![c.err(tok, format!("Unexpected token '{}' in pattern", tok.lexeme))])
}
