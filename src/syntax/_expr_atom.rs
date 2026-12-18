//! Primary, atom, string concatenation, and lambda expression parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_expr_coll::{parse_brace_expr, parse_list_expr, parse_paren_expr};
use crate::syntax::_expr_postfix::{parse_call_args, parse_subscript_slice};
use crate::syntax::_fstring::parse_fstring_parts;
use crate::syntax::_lex_esc::strip_py_quotes;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind, FStringPart};
use crate::syntax::expr_parser::parse_single_expr;
use crate::syntax::token::{Span, TokenKind};

/// Parse `atom` followed by zero or more `.attr`, `[slice]`, `(args)` suffixes.
pub(super) fn parse_primary(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let expr = parse_atom(c)?;
    if c.peek_opt().is_some_and(|t| matches!(t.lexeme.as_str(), "." | "[" | "("))
    {
        return finish_postfix(c, expr);
    }
    Ok(expr)
}

/// Parse zero or more `.attr`, `[slice]`, `(args)` suffixes onto `expr`.
pub(super) fn finish_postfix(c: &mut TokCursor<'_>, mut expr: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    while let Some(tok) = c.peek_opt()
    {
        if tok.is_op(".") { expr = parse_attr_suffix(c, expr)?; }
        else if tok.is_op("[")
        {
            c.advance()?;
            let slice = parse_subscript_slice(c)?;
            let span = expr.span.to(c.prev_span());
            let id = c.alloc();
            expr = Expr { id, span, kind: ExprKind::Subscript { value: Box::new(expr), slice: Box::new(slice) } };
        }
        else if tok.is_op("(")
        {
            c.advance()?;
            let (args, keywords) = parse_call_args(c)?;
            let span = expr.span.to(c.prev_span());
            let id = c.alloc();
            expr = Expr { id, span, kind: ExprKind::Call { func: Box::new(expr), args, keywords } };
        }
        else { break; }
    }
    Ok(expr)
}

fn parse_attr_suffix(c: &mut TokCursor<'_>, expr: Expr) -> Result<Expr, Vec<Diagnostic>>
{
    c.advance()?;
    let attr_tok = c.peek()?;
    if !matches!(attr_tok.kind, TokenKind::Ident(_))
    {
        return Err(vec![c.err(attr_tok, format!("Expected attribute name, got '{}'", attr_tok.lexeme))]);
    }
    let attr = c.advance()?.lexeme.clone();
    let span = expr.span.to(c.prev_span());
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Attribute { value: Box::new(expr), attr } })
}

/// Parse a primary atom expression (minimal stack frame for bracket recursion).
pub(super) fn parse_atom(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    if matches!(tok.lexeme.as_str(), "(" | "[" | "{") { return parse_bracket_atom(c); }
    parse_leaf_atom(c)
}

/// Parse a bracketed atom (`(...)`, `[...]`, `{...}`) with minimal stack frame overhead.
pub(super) fn parse_bracket_atom(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let open = c.advance()?;
    let start = open.span;
    let kind = match open.lexeme.as_str()
    {
        "(" => parse_paren_expr(c)?,
        "[" => parse_list_expr(c)?,
        _ => parse_brace_expr(c)?,
    };
    let id = c.alloc();
    Ok(Expr { id, span: start.to(c.prev_span()), kind })
}

pub(super) fn parse_leaf_atom(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let tok = c.peek()?;
    let start = tok.span;
    if tok.is_op("...")
    {
        c.advance()?;
        let id = c.alloc();
        return Ok(Expr { id, span: start, kind: ExprKind::Ellipsis });
    }
    if matches!(&tok.kind, TokenKind::Str { .. } | TokenKind::RawPyStr(_)) { return parse_str_chain(c); }
    let t = c.advance()?;
    let kind = match &t.kind
    {
        TokenKind::Ident(s) if s == "True" => ExprKind::Bool(true),
        TokenKind::Ident(s) if s == "False" => ExprKind::Bool(false),
        TokenKind::Ident(s) if s == "None" => ExprKind::NoneLit,
        TokenKind::Ident(s) if s == "yield" => return Err(vec![c.err(t, "'yield' is not supported yet")]),
        TokenKind::Ident(s) if !t.is_valid_ident() =>
        {
            return Err(vec![c.err(t, format!("Unexpected keyword '{s}' in expression"))]);
        }
        TokenKind::Ident(s) => ExprKind::Name(s.clone()),
        TokenKind::Int(v) => ExprKind::Int(v.clone()),
        TokenKind::Float(v) => ExprKind::Float(*v),
        TokenKind::Bytes(v) => ExprKind::Bytes(v.clone()),
        _ => return Err(vec![c.err(t, format!("Unexpected token '{}' in expression", t.lexeme))]),
    };
    let id = c.alloc();
    Ok(Expr { id, span: start, kind })
}

fn parse_str_chain(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let start = c.peek()?.span;
    let f_depth = c.depth + 1;
    let mut is_any_f = false;
    let mut is_any_raw_py = false;
    let mut raw_lexemes: Vec<String> = Vec::new();
    let mut parts: Vec<FStringPart> = Vec::new();

    while let Some(nxt) = c.peek_opt()
    {
        if !matches!(nxt.kind, TokenKind::Str { .. } | TokenKind::RawPyStr(_)) { break; }
        let t = c.advance()?;
        raw_lexemes.push(t.lexeme.clone());
        match &t.kind
        {
            TokenKind::Str { value, is_fstring: true, raw } =>
            {
                is_any_f = true;
                parts.extend(parse_fstring_parts(value, *raw, t.span, c.filename, c.next_id, f_depth)?);
            }
            TokenKind::Str { value, is_fstring: false, .. } => parts.push(FStringPart::Literal(value.clone())),
            TokenKind::RawPyStr(raw_src) =>
            {
                is_any_raw_py = true;
                parts.push(FStringPart::Literal(strip_py_quotes(raw_src)));
            }
            _ => {}
        }
    }
    let span = start.to(c.prev_span());
    let id = c.alloc();
    if is_any_f { return Ok(Expr { id, span, kind: ExprKind::FString { parts } }); }
    if is_any_raw_py { return Ok(Expr { id, span, kind: ExprKind::RawPyStr(raw_lexemes.join(" ")) }); }
    let mut combined = String::new();
    for p in parts { if let FStringPart::Literal(s) = p { combined.push_str(&s); } }
    Ok(Expr { id, span, kind: ExprKind::Str(combined) })
}

/// Parse `lambda [p1, p2, ...]: body`.
pub(super) fn parse_lambda(c: &mut TokCursor<'_>, start: Span) -> Result<Expr, Vec<Diagnostic>>
{
    let mut g = c.guard_depth(start)?;
    let c = &mut *g;
    let mut params = Vec::new();
    if !c.match_op(":")
    {
        loop
        {
            let _ = c.match_op("**") || c.match_op("*");
            let tok = c.peek()?;
            if !tok.is_valid_ident()
            {
                return Err(vec![c.err(tok, "Expected lambda parameter name")]);
            }
            params.push(c.advance()?.lexeme.clone());
            if c.match_op("=") { let _ = parse_single_expr(c)?; }
            if c.match_op(",")
            {
                if c.peek()?.is_op(":") { break; }
            }
            else { break; }
        }
        c.expect_op(":")?;
    }
    let body = Box::new(parse_single_expr(c)?);
    let span = start.to(body.span);
    let id = c.alloc();
    Ok(Expr { id, span, kind: ExprKind::Lambda { params, body } })
}
