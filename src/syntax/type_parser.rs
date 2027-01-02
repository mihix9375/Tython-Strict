//! Recursive-descent parser for Tython type annotations.

use crate::diagnostics::Diagnostic;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::_type_sub::{parse_annotated, parse_callable, parse_dict_field, parse_literal_args};
use crate::syntax::ast::{NodeId, TypeNode};
use crate::syntax::lexer::tokenize;
use crate::syntax::token::{Token, TokenKind};

/// Parse a standalone type annotation string into a `TypeNode`.
pub fn parse_type_str(src: &str, filename: &str) -> Result<TypeNode, Vec<Diagnostic>>
{
    let raw = tokenize(src, filename)?;
    let mut next_id: NodeId = 0;
    parse_type_tokens(&raw, filename, &mut next_id)
}

/// Parse a token slice into a `TypeNode`, ignoring layout tokens.
pub fn parse_type_tokens(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<TypeNode, Vec<Diagnostic>>
{
    let filtered: Vec<Token> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent | TokenKind::Eof))
        .cloned()
        .collect();
    if filtered.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Empty type annotation")]);
    }
    let mut c = TokCursor::new(&filtered, filename, next_id, "Unexpected end of type annotation");
    let node = parse_union(&mut c)?;
    if !c.at_end()
    {
        let tok = c.peek()?;
        return Err(vec![c.err(tok, format!("Unexpected token '{}' in type annotation", tok.lexeme))]);
    }
    Ok(node)
}

pub(super) fn parse_union(c: &mut TokCursor<'_>) -> Result<TypeNode, Vec<Diagnostic>>
{
    let first = parse_atom(c)?;
    if !c.match_op("|") { return Ok(first); }
    finish_union(c, first)
}

fn finish_union(c: &mut TokCursor<'_>, first: TypeNode) -> Result<TypeNode, Vec<Diagnostic>>
{
    let mut members = vec![first, parse_atom(c)?];
    while c.match_op("|") { members.push(parse_atom(c)?); }
    let span = members[0].span().to(members[members.len() - 1].span());
    let id = c.alloc();
    Ok(TypeNode::Union { id, members, span })
}

fn parse_atom(c: &mut TokCursor<'_>) -> Result<TypeNode, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    if matches!(tok.kind, TokenKind::Ident(_)) { return parse_named(c); }
    if let TokenKind::Str { value, is_fstring: false, .. } = &tok.kind
    {
        let (src, sp) = (value.clone(), tok.span);
        c.advance()?;
        let raw = tokenize(&src, c.filename).map_err(|mut ds| { for d in &mut ds { d.line = sp.line; d.col = sp.col; d.end_line = sp.end_line; d.end_col = sp.end_col; } ds })?;
        return parse_type_tokens(&raw, c.filename, c.next_id).map_err(|mut ds| { for d in &mut ds { d.line = sp.line; d.col = sp.col; d.end_line = sp.end_line; d.end_col = sp.end_col; } ds });
    }
    if tok.is_op("{")
    {
        let open_span = c.advance()?.span;
        let mut g = c.guard_depth(open_span)?;
        let fields = g.delimited("}", parse_dict_field)?;
        let span = open_span.to(g.prev_span());
        let id = g.alloc();
        return Ok(TypeNode::DictShape { id, fields, span });
    }
    if tok.is_op("(")
    {
        let open_span = c.advance()?.span;
        let mut g = c.guard_depth(open_span)?;
        let inner = parse_union(&mut g)?;
        g.expect_op(")")?;
        return Ok(inner);
    }
    if tok.is_op("...")
    {
        let t = c.advance()?;
        let id = c.alloc();
        return Ok(TypeNode::Ellipsis { id, span: t.span });
    }
    Err(vec![c.err(tok, format!("Unexpected token '{}' in type annotation", tok.lexeme))])
}

fn parse_named(c: &mut TokCursor<'_>) -> Result<TypeNode, Vec<Diagnostic>>
{
    let first = c.advance()?;
    let start_span = first.span;
    let mut parts = vec![first.lexeme.clone()];
    while c.match_op(".")
    {
        let nxt = c.peek()?;
        if !matches!(nxt.kind, TokenKind::Ident(_))
        {
            return Err(vec![c.err(nxt, format!("Expected identifier after '.', got '{}'", nxt.lexeme))]);
        }
        parts.push(c.advance()?.lexeme.clone());
    }
    let name = parts.join(".");
    if !c.match_op("[")
    {
        let id = c.alloc();
        return Ok(TypeNode::Named { id, name, args: Vec::new(), span: start_span.to(c.prev_span()) });
    }
    let open_span = c.prev_span();
    let mut g = c.guard_depth(open_span)?;
    if name == "Literal" || name == "typing.Literal" { return parse_literal_args(&mut g, start_span); }
    if matches!(name.as_str(), "Annotated" | "typing.Annotated" | "typing_extensions.Annotated")
    {
        return parse_annotated(&mut g, start_span);
    }
    if matches!(name.as_str(), "Callable" | "typing.Callable" | "collections.abc.Callable")
    {
        return parse_callable(&mut g, start_span);
    }
    if matches!(name.as_str(), "tuple" | "typing.Tuple") && g.peek().is_ok_and(|t| t.is_op("("))
        && g.tokens.get(g.pos + 1).is_some_and(|t| t.is_op(")"))
        && g.tokens.get(g.pos + 2).is_some_and(|t| t.is_op("]"))
    {
        g.advance()?; g.advance()?; g.advance()?;
        let id = g.alloc();
        return Ok(TypeNode::EmptyTuple { id, span: start_span.to(g.prev_span()) });
    }
    let mut args = Vec::new();
    while !g.match_op("]")
    {
        args.push(parse_union(&mut g)?);
        if !g.match_op(",") { g.expect_op("]")?; break; }
    }
    if args.is_empty() { return Err(vec![g.err(&g.tokens[g.pos - 1], "Expected at least one type argument")]); }
    let id = g.alloc();
    Ok(TypeNode::Named { id, name, args, span: start_span.to(g.prev_span()) })
}
