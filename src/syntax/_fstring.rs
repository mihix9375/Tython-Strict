//! F-string template splitter and interpolation expression parser.

use crate::diagnostics::Diagnostic;
use crate::syntax::_lex_str::decode_escape_char;
use crate::syntax::ast::{Expr, FStringPart, NodeId};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::lexer::tokenize;
use crate::syntax::token::{Span, Token, TokenKind};

/// Split an f-string template into `Vec<FStringPart>`.
pub(super) fn parse_fstring_parts(
    template: &str,
    raw: bool,
    span: Span,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Vec<FStringPart>, Vec<Diagnostic>>
{
    let mut parts: Vec<FStringPart> = Vec::new();
    let mut lit = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len()
    {
        let ch = chars[i];
        if ch == '{'
        {
            if i + 1 < chars.len() && chars[i + 1] == '{'
            {
                lit.push('{');
                i += 2;
                continue;
            }
            if !lit.is_empty() { parts.push(FStringPart::Literal(std::mem::take(&mut lit))); }
            let (end_idx, expr_str, fmt_spec) = scan_interp(&chars, i + 1, span, filename)?;
            let expr = parse_interp_expr(&expr_str, span, filename, next_id)?;
            parts.push(FStringPart::Interp { expr: Box::new(expr), fmt_spec });
            i = end_idx + 1;
            continue;
        }
        if ch == '}'
        {
            if i + 1 < chars.len() && chars[i + 1] == '}'
            {
                lit.push('}');
                i += 2;
                continue;
            }
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Single '}' not allowed in f-string")]);
        }
        if ch == '\\' && !raw && i + 1 < chars.len()
        {
            let next = chars[i + 1];
            if next == '\n' { i += 2; continue; }
            if let Some(dec) = decode_escape_char(next) { lit.push(dec); i += 2; continue; }
        }
        lit.push(ch);
        i += 1;
    }
    if !lit.is_empty() { parts.push(FStringPart::Literal(lit)); }
    Ok(parts)
}

fn scan_interp(
    chars: &[char],
    start: usize,
    span: Span,
    filename: &str,
) -> Result<(usize, String, Option<String>), Vec<Diagnostic>>
{
    let mut depth: usize = 1;
    let mut i = start;
    let mut colon_idx: Option<usize> = None;
    let mut quote: Option<(char, usize)> = None;

    while i < chars.len()
    {
        let ch = chars[i];
        if let Some((q, qlen)) = quote
        {
            if ch == '\\' { i += 2; continue; }
            if ch == q && (qlen == 1 || (i + 2 < chars.len() && chars[i + 1] == q && chars[i + 2] == q))
            {
                i += qlen;
                quote = None;
                continue;
            }
            i += 1;
            continue;
        }
        if ch == '"' || ch == '\''
        {
            let triple = i + 2 < chars.len() && chars[i + 1] == ch && chars[i + 2] == ch;
            let qlen = if triple { 3 } else { 1 };
            quote = Some((ch, qlen));
            i += qlen;
            continue;
        }
        match ch
        {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' =>
            {
                depth -= 1;
                if depth == 0 && ch == '}'
                {
                    let expr_end = colon_idx.unwrap_or(i);
                    let expr_str: String = chars[start..expr_end].iter().collect();
                    let fmt_spec = colon_idx.map(|c| chars[c + 1..i].iter().collect());
                    return Ok((i, expr_str, fmt_spec));
                }
            }
            ':' if depth == 1 && colon_idx.is_none() => colon_idx = Some(i),
            _ => {}
        }
        i += 1;
    }
    Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unclosed '{' in f-string")])
}

fn parse_interp_expr(
    src: &str,
    span: Span,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Expr, Vec<Diagnostic>>
{
    let trimmed = strip_conversion(src.trim());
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
    parse_expr(&toks, filename, next_id)
}

fn strip_conversion(s: &str) -> &str
{
    for suffix in ["!r", "!s", "!a"]
    {
        if let Some(prefix) = s.strip_suffix(suffix) { return prefix.trim_end(); }
    }
    s
}
