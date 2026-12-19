//! Mapping, class, and literal value pattern helpers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_tok_cursor::TokCursor;
use crate::syntax::ast::{Expr, ExprKind, Pattern, PatternKind, UnaryOp};
use crate::syntax::pattern_parser::parse_as_pattern;
use crate::syntax::token::{Span, TokenKind};

/// Parse `{k: pat, **rest}` mapping pattern.
pub(super) fn parse_mapping_pattern(c: &mut TokCursor<'_>) -> Result<Pattern, Vec<Diagnostic>>
{
    let start = c.advance()?.span;
    let mut g = c.guard_depth(start)?;
    let c = &mut *g;
    let mut keys = Vec::new();
    let mut patterns = Vec::new();
    let mut rest: Option<String> = None;
    while !c.match_op("}")
    {
        if c.match_op("**")
        {
            if rest.is_some() { return Err(vec![c.err(c.peek()?, "Duplicate '**' in mapping pattern")]); }
            let tok = c.peek()?;
            if !tok.is_valid_ident() || tok.lexeme == "_"
            {
                return Err(vec![c.err(tok, "Invalid '**' name in mapping pattern")]);
            }
            rest = Some(c.advance()?.lexeme.clone());
        }
        else
        {
            if rest.is_some() { return Err(vec![c.err(c.peek()?, "'**' must be last in mapping pattern")]); }
            let k = parse_value_expr(c)?;
            c.expect_op(":")?;
            let p = parse_as_pattern(c)?;
            keys.push(k);
            patterns.push(p);
        }
        if !c.match_op(",") { c.expect_op("}")?; break; }
    }
    let id = c.alloc();
    Ok(Pattern { id, span: start.to(c.prev_span()), kind: PatternKind::MatchMapping { keys, patterns, rest } })
}

/// Parse capture `x`, wildcard `_`, dotted value `M.X`, or class `Cls(p, k=v)`.
pub(super) fn parse_ident_or_class(c: &mut TokCursor<'_>, start: Span) -> Result<Pattern, Vec<Diagnostic>>
{
    let (expr, first, has_dot) = parse_cls_path(c, start)?;
    if !c.match_op("(")
    {
        let id = c.alloc();
        if has_dot { return Ok(Pattern { id, span: expr.span, kind: PatternKind::MatchValue(Box::new(expr)) }); }
        let name = if first == "_" { None } else { Some(first) };
        return Ok(Pattern { id, span: start, kind: PatternKind::MatchAs { pattern: None, name } });
    }
    let open_span = c.prev_span();
    let mut g = c.guard_depth(open_span)?;
    let mut pos_pats = Vec::new();
    let mut kwd_attrs = Vec::new();
    let mut kwd_pats = Vec::new();
    while !g.match_op(")")
    {
        let is_kw = g.peek()?.is_valid_ident() && g.tokens.get(g.pos + 1).is_some_and(|t| t.is_op("="));
        if is_kw
        {
            let k = g.advance()?.lexeme.clone();
            g.expect_op("=")?;
            kwd_attrs.push(k);
            kwd_pats.push(parse_as_pattern(&mut g)?);
        }
        else if !kwd_attrs.is_empty()
        {
            return Err(vec![g.err(g.peek()?, "Positional pattern follows keyword pattern")]);
        }
        else { pos_pats.push(parse_as_pattern(&mut g)?); }
        if !g.match_op(",") { g.expect_op(")")?; break; }
    }
    let id = g.alloc();
    let kind = PatternKind::MatchClass { cls: Box::new(expr), patterns: pos_pats, kwd_attrs, kwd_patterns: kwd_pats };
    Ok(Pattern { id, span: start.to(g.prev_span()), kind })
}

fn parse_cls_path(c: &mut TokCursor<'_>, start: Span) -> Result<(Expr, String, bool), Vec<Diagnostic>>
{
    let first = c.advance()?.lexeme.clone();
    let id0 = c.alloc();
    let mut expr = Expr { id: id0, span: start, kind: ExprKind::Name(first.clone()) };
    let mut has_dot = false;
    while c.match_op(".")
    {
        has_dot = true;
        let attr_tok = c.peek()?;
        if !attr_tok.is_valid_ident()
        {
            return Err(vec![c.err(attr_tok, "Expected attribute name in pattern")]);
        }
        let attr = c.advance()?.lexeme.clone();
        let span = expr.span.to(c.prev_span());
        let id = c.alloc();
        expr = Expr { id, span, kind: ExprKind::Attribute { value: Box::new(expr), attr } };
    }
    Ok((expr, first, has_dot))
}

/// Parse a literal or dotted attribute value expression inside a pattern or mapping key.
pub(super) fn parse_value_expr(c: &mut TokCursor<'_>) -> Result<Expr, Vec<Diagnostic>>
{
    let start = c.peek()?.span;
    let neg = c.match_op("-");
    let tok = c.advance()?;
    let kind = match &tok.kind
    {
        TokenKind::Int(v) => ExprKind::Int(v.clone()),
        TokenKind::Float(v) => ExprKind::Float(*v),
        TokenKind::Str { value, is_fstring: false, .. } if !neg =>
        {
            let mut s = value.clone();
            while let Some(nxt) = c.peek_opt()
            {
                let TokenKind::Str { value: v2, is_fstring: false, .. } = &nxt.kind else { break; };
                s.push_str(v2);
                c.advance()?;
            }
            ExprKind::Str(s)
        }
        TokenKind::RawPyStr(raw) if !neg => ExprKind::RawPyStr(raw.clone()),
        TokenKind::Bytes(b) if !neg =>
        {
            let mut s = b.clone();
            while let Some(nxt) = c.peek_opt()
            {
                let TokenKind::Bytes(b2) = &nxt.kind else { break; };
                s.push_str(b2);
                c.advance()?;
            }
            ExprKind::Bytes(s)
        }
        TokenKind::Ident(s) if !neg && s == "True" => ExprKind::Bool(true),
        TokenKind::Ident(s) if !neg && s == "False" => ExprKind::Bool(false),
        TokenKind::Ident(s) if !neg && s == "None" => ExprKind::NoneLit,
        TokenKind::Ident(s) if !neg && tok.is_valid_ident() =>
        {
            let id0 = c.alloc();
            let mut expr = Expr { id: id0, span: tok.span, kind: ExprKind::Name(s.clone()) };
            while c.match_op(".")
            {
                let attr_tok = c.peek()?;
                if !attr_tok.is_valid_ident()
                {
                    return Err(vec![c.err(attr_tok, "Expected attribute in pattern value")]);
                }
                let attr = c.advance()?.lexeme.clone();
                let id = c.alloc();
                expr = Expr { id, span: expr.span.to(c.prev_span()), kind: ExprKind::Attribute { value: Box::new(expr), attr } };
            }
            return Ok(expr);
        }
        _ => return Err(vec![c.err(tok, format!("Invalid value '{}' in pattern", tok.lexeme))]),
    };
    let id = c.alloc();
    let base = Expr { id, span: tok.span, kind };
    if neg
    {
        let uid = c.alloc();
        Ok(Expr { id: uid, span: start.to(tok.span), kind: ExprKind::Unary { op: UnaryOp::Neg, operand: Box::new(base) } })
    }
    else { Ok(base) }
}
