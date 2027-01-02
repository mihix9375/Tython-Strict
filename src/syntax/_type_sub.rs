//! Sub-parsers for `Literal[...]`, `Callable[...]`, and dict-shape fields.

use crate::diagnostics::Diagnostic;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{DictShapeField, TypeNode};
use crate::syntax::token::{Span, TokenKind};
use crate::syntax::type_parser::parse_union;
use crate::types::LiteralVal;

/// Parse `Literal[...]` arguments into a single literal or union type node.
pub(super) fn parse_literal_args(c: &mut TokCursor<'_>, start_span: Span) -> Result<TypeNode, Vec<Diagnostic>>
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
    if !neg && matches!(&cur.kind, TokenKind::Ident(s) if s == "None")
    {
        c.advance()?;
        let span = start.to(c.prev_span());
        let id = c.alloc();
        return Ok(TypeNode::Named { id, name: "None".to_string(), args: Vec::new(), span });
    }
    let val = match &cur.kind
    {
        TokenKind::Ident(s) if !neg && (s == "True" || s == "False") => { c.advance()?; LiteralVal::Bool(s == "True") }
        TokenKind::Str { value, is_fstring: false, .. } if !neg => { let s = value.clone(); c.advance()?; LiteralVal::Str(s) }
        TokenKind::Bytes(b) if !neg => { let s = b.clone(); c.advance()?; LiteralVal::Bytes(s) }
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

/// Parse `Annotated[T, meta1, ...]` keeping metadata expressions for codegen.
pub(super) fn parse_annotated(c: &mut TokCursor<'_>, start: Span) -> Result<TypeNode, Vec<Diagnostic>>
{
    let inner = Box::new(parse_union(c)?);
    let mut meta = Vec::new();
    while c.match_op(",")
    {
        if c.match_op("]") { break; }
        meta.push(crate::syntax::expr_parser::parse_single_expr(c)?);
    }
    if meta.is_empty()
    {
        return Err(vec![c.err(&c.tokens[c.pos.saturating_sub(1)], "Annotated[...] requires metadata arguments")]);
    }
    if !c.tokens.get(c.pos.saturating_sub(1)).is_some_and(|t| t.is_op("]")) { c.expect_op("]")?; }
    let id = c.alloc();
    Ok(TypeNode::Annotated { id, inner, meta, span: start.to(c.prev_span()) })
}

/// Parse `Callable[[P1, ...], R]`, `Callable[..., R]`, `Callable[P, R]`, or `Callable[Concatenate[..., P], R]`.
pub(super) fn parse_callable(c: &mut TokCursor<'_>, start: Span) -> Result<TypeNode, Vec<Diagnostic>>
{
    let params = if c.match_op("...")
    {
        let id = c.alloc();
        vec![TypeNode::Ellipsis { id, span: c.prev_span() }]
    }
    else if c.match_op("[")
    {
        let mut ps = Vec::new();
        while !c.match_op("]")
        {
            ps.push(parse_union(c)?);
            if !c.match_op(",") { c.expect_op("]")?; break; }
        }
        ps
    }
    else
    {
        vec![parse_union(c)?]
    };
    c.expect_op(",")?;
    let ret = Box::new(parse_union(c)?);
    c.match_op(",");
    c.expect_op("]")?;
    let id = c.alloc();
    Ok(TypeNode::Callable { id, params, ret, span: start.to(c.prev_span()) })
}

/// Parse a single `"key"?: T` dict-shape field entry.
pub(super) fn parse_dict_field(c: &mut TokCursor<'_>) -> Result<DictShapeField, Vec<Diagnostic>>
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
