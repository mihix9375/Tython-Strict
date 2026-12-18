//! Recursive-descent parser for Tython type annotations.

use crate::diagnostics::Diagnostic;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{DictShapeField, NodeId, TypeNode};
use crate::syntax::lexer::tokenize;
use crate::syntax::token::{Span, Token, TokenKind};
use crate::types::LiteralVal;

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

fn parse_union(c: &mut TokCursor<'_>) -> Result<TypeNode, Vec<Diagnostic>>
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
    if name == "Callable" || name == "typing.Callable" { return parse_callable(&mut g, start_span); }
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

fn parse_literal_args(c: &mut TokCursor<'_>, start_span: Span) -> Result<TypeNode, Vec<Diagnostic>>
{
    let items = c.delimited("]", parse_literal_item)?;
    if items.is_empty() { return Err(vec![c.err(&c.tokens[c.pos - 1], "Literal[...] requires at least one value")]); }
    if items.len() == 1 { return Ok(items.into_iter().next().unwrap()); }
    let id = c.alloc();
    Ok(TypeNode::Union { id, members: items, span: start_span.to(c.prev_span()) })
}

fn parse_literal_item(c: &mut TokCursor<'_>) -> Result<TypeNode, Vec<Diagnostic>>
{
    let start = c.peek()?.span;
    let neg = c.match_op("-");
    let cur = c.peek()?;
    let val = match &cur.kind
    {
        TokenKind::Ident(s) if !neg && (s == "True" || s == "False") => { c.advance()?; LiteralVal::Bool(s == "True") }
        TokenKind::Str { value, is_fstring: false, .. } if !neg => { let s = value.clone(); c.advance()?; LiteralVal::Str(s) }
        TokenKind::Int(s) =>
        {
            let raw = if neg { format!("-{s}") } else { s.clone() };
            let v: i128 = raw.parse().map_err(|_| vec![c.err(cur, format!("Integer literal '{raw}' out of Literal[...] range"))])?;
            c.advance()?;
            LiteralVal::Int(v)
        }
        _ => return Err(vec![c.err(cur, format!("Invalid literal '{}' in Literal[...]", cur.lexeme))]),
    };
    let span = start.to(c.prev_span());
    let id = c.alloc();
    Ok(TypeNode::Literal { id, value: val, span })
}

fn parse_callable(c: &mut TokCursor<'_>, start: Span) -> Result<TypeNode, Vec<Diagnostic>>
{
    let params = if c.match_op("...")
    {
        let id = c.alloc();
        vec![TypeNode::Ellipsis { id, span: c.prev_span() }]
    }
    else
    {
        c.expect_op("[")?;
        let mut ps = Vec::new();
        while !c.match_op("]")
        {
            ps.push(parse_union(c)?);
            if !c.match_op(",") { c.expect_op("]")?; break; }
        }
        ps
    };
    c.expect_op(",")?;
    let ret = Box::new(parse_union(c)?);
    c.match_op(",");
    c.expect_op("]")?;
    let id = c.alloc();
    Ok(TypeNode::Callable { id, params, ret, span: start.to(c.prev_span()) })
}

fn parse_dict_field(c: &mut TokCursor<'_>) -> Result<DictShapeField, Vec<Diagnostic>>
{
    let key_tok = c.peek()?;
    let key = match &key_tok.kind
    {
        TokenKind::Str { value, is_fstring: false, .. } => value.clone(),
        _ => return Err(vec![c.err(key_tok, format!("Expected string key in dict shape, got '{}'", key_tok.lexeme))]),
    };
    c.advance()?;
    let required = !c.match_op("?");
    c.expect_op(":")?;
    let type_node = parse_union(c)?;
    let span = key_tok.span.to(type_node.span());
    let id = c.alloc();
    Ok(DictShapeField { id, key, type_node, required, span })
}
