//! F-string template splitter and interpolation expression parser.

use crate::diagnostics::Diagnostic;
use crate::syntax::_fstring_scan::scan_interp;
use crate::syntax::_lex_esc::decode_fstr_escape;
use crate::syntax::_tok_cursor::MAX_NESTING_DEPTH;
use crate::syntax::ast::{Expr, FStringPart, NodeId};
use crate::syntax::expr_parser::parse_expr_at_depth;
use crate::syntax::lexer::tokenize;
use crate::syntax::token::{Span, Token, TokenKind};

/// Split an f-string template into `Vec<FStringPart>`, separating `\N{NAME}` escapes cleanly.
pub(super) fn parse_fstring_parts(
    template: &str,
    raw: bool,
    span: Span,
    filename: &str,
    next_id: &mut NodeId,
    depth: usize,
) -> Result<Vec<FStringPart>, Vec<Diagnostic>>
{
    if depth >= MAX_NESTING_DEPTH
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Maximum nesting depth exceeded")]);
    }
    let mut parts: Vec<FStringPart> = Vec::new();
    let mut lit = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len()
    {
        let ch = chars[i];
        if ch == '{'
        {
            if i + 1 < chars.len() && chars[i + 1] == '{' { lit.push('{'); i += 2; continue; }
            if !lit.is_empty() { parts.push(FStringPart::Literal(std::mem::take(&mut lit))); }
            let sc = scan_interp(&chars, i + 1, span, filename)?;
            if !raw
            {
                if let Some(ref spec) = sc.fmt_spec { validate_named_unicode(spec, span, filename)?; }
            }
            if let Some(pref) = sc.debug_prefix { parts.push(FStringPart::Literal(pref)); }
            let expr = parse_interp_expr(&sc.expr_str, span, filename, next_id, depth + 1)?;
            let fmt_exprs = match &sc.fmt_spec { Some(s) => parse_fmt_spec_exprs(s, span, filename, next_id, depth + 1)?, None => Vec::new() };
            parts.push(FStringPart::Interp { expr: Box::new(expr), conversion: sc.conversion, fmt_spec: sc.fmt_spec, fmt_exprs });
            i = sc.end_idx + 1;
            continue;
        }
        if ch == '}'
        {
            if i + 1 < chars.len() && chars[i + 1] == '}' { lit.push('}'); i += 2; continue; }
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Single '}' not allowed in f-string")]);
        }
        if ch == '\\' && !raw && i + 1 < chars.len()
        {
            let next = chars[i + 1];
            if matches!(next, '{' | '}') { lit.push('\\'); i += 1; continue; }
            if next == 'N' && chars.get(i + 2) == Some(&'{')
            {
                if let Some(rel) = chars[i + 3..].iter().position(|&c| c == '}')
                {
                    if !lit.is_empty() { parts.push(FStringPart::Literal(std::mem::take(&mut lit))); }
                    let name: String = chars[i + 3..i + 3 + rel].iter().collect();
                    if !crate::syntax::_unicode_name::is_valid_unicode_name(&name)
                    {
                        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Unknown Unicode character name in \\N{{{name}}}"))]);
                    }
                    parts.push(FStringPart::NamedUnicode(format!("\\N{{{name}}}")));
                    i = i + 3 + rel + 1;
                    continue;
                }
            }
            i = decode_fstr_escape(&chars, i, &mut lit);
            continue;
        }
        lit.push(ch);
        i += 1;
    }
    if !lit.is_empty() { parts.push(FStringPart::Literal(lit)); }
    Ok(parts)
}

/// Split a regular string that contains `\N{NAME}` escapes into `Literal` / `NamedUnicode` parts.
pub(super) fn split_named_unicode_parts(text: &str) -> Vec<FStringPart>
{
    let mut parts = Vec::new();
    let mut lit = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len()
    {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'N') && chars.get(i + 2) == Some(&'{')
        {
            if let Some(rel) = chars[i + 3..].iter().position(|&c| c == '}')
            {
                if !lit.is_empty() { parts.push(FStringPart::Literal(std::mem::take(&mut lit))); }
                let name: String = chars[i + 3..i + 3 + rel].iter().collect();
                parts.push(FStringPart::NamedUnicode(format!("\\N{{{name}}}")));
                i = i + 3 + rel + 1;
                continue;
            }
        }
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'\\') { lit.push('\\'); i += 2; continue; }
        lit.push(chars[i]);
        i += 1;
    }
    if !lit.is_empty() { parts.push(FStringPart::Literal(lit)); }
    parts
}

fn validate_named_unicode(spec: &str, span: Span, filename: &str) -> Result<(), Vec<Diagnostic>>
{
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    while i < chars.len()
    {
        if chars[i] == '\\'
        {
            if chars.get(i + 1) == Some(&'\\') { i += 2; continue; }
            if chars.get(i + 1) == Some(&'N') && chars.get(i + 2) == Some(&'{')
            {
                let Some(rel) = chars[i + 3..].iter().position(|&c| c == '}') else
                {
                    return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Malformed \\N{...} escape in f-string format spec")]);
                };
                let name: String = chars[i + 3..i + 3 + rel].iter().collect();
                if !crate::syntax::_unicode_name::is_valid_unicode_name(&name)
                {
                    return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Unknown Unicode character name in \\N{{{name}}}"))]);
                }
                i = i + 3 + rel + 1;
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

fn parse_interp_expr(
    src: &str,
    span: Span,
    filename: &str,
    next_id: &mut NodeId,
    depth: usize,
) -> Result<Expr, Vec<Diagnostic>>
{
    let trimmed = src.trim();
    if trimmed.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Empty expression in f-string")]);
    }
    let raw_toks = tokenize(trimmed, filename)?;
    let toks: Vec<Token> = raw_toks
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent | TokenKind::Eof))
        .map(|mut t|
        {
            t.span.line += span.line - 1;
            t.span.end_line += span.line - 1;
            t
        })
        .collect();
    parse_expr_at_depth(&toks, filename, next_id, depth)
}

fn parse_fmt_spec_exprs(spec: &str, span: Span, filename: &str, next_id: &mut NodeId, depth: usize) -> Result<Vec<Expr>, Vec<Diagnostic>>
{
    let (mut out, chars, mut i): (Vec<Expr>, Vec<char>, usize) = (Vec::new(), spec.chars().collect(), 0);
    while i < chars.len()
    {
        if chars[i] == '{'
        {
            if chars.get(i + 1) == Some(&'{') { i += 2; continue; }
            let sc = scan_interp(&chars, i + 1, span, filename)?;
            out.push(parse_interp_expr(&sc.expr_str, span, filename, next_id, depth)?);
            if let Some(ref nested) = sc.fmt_spec { out.extend(parse_fmt_spec_exprs(nested, span, filename, next_id, depth + 1)?); }
            i = sc.end_idx + 1; continue;
        }
        i += 1;
    }
    Ok(out)
}
