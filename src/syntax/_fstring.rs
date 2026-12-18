//! F-string template splitter and interpolation expression parser.

use crate::diagnostics::Diagnostic;
use crate::syntax::_lex_esc::decode_fstr_escape;
use crate::syntax::_tok_cursor::MAX_NESTING_DEPTH;
use crate::syntax::ast::{Expr, FStringPart, NodeId};
use crate::syntax::expr_parser::parse_expr_at_depth;
use crate::syntax::lexer::tokenize;
use crate::syntax::token::{Span, Token, TokenKind};

/// Split an f-string template into `Vec<FStringPart>`.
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
            if i + 1 < chars.len() && chars[i + 1] == '{'
            {
                lit.push('{');
                i += 2;
                continue;
            }
            if !lit.is_empty() { parts.push(FStringPart::Literal(std::mem::take(&mut lit))); }
            let (end_idx, expr_str, conversion, fmt_spec) = scan_interp(&chars, i + 1, span, filename)?;
            let expr = parse_interp_expr(&expr_str, span, filename, next_id, depth + 1)?;
            parts.push(FStringPart::Interp { expr: Box::new(expr), conversion, fmt_spec });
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
            i = decode_fstr_escape(&chars, i, &mut lit);
            continue;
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
) -> Result<(usize, String, Option<char>, Option<String>), Vec<Diagnostic>>
{
    let mut depth: usize = 1;
    let mut i = start;
    let mut conv_idx: Option<usize> = None;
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
        let in_expr_or_nested = depth > 1 || (conv_idx.is_none() && colon_idx.is_none());
        if in_expr_or_nested && (ch == '"' || ch == '\'')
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
            '}' =>
            {
                if depth == 1
                {
                    let conversion = extract_conversion(chars, conv_idx, colon_idx.unwrap_or(i), span, filename)?;
                    let expr_end = conv_idx.or(colon_idx).unwrap_or(i);
                    let expr_str: String = chars[start..expr_end].iter().collect();
                    let fmt_spec = colon_idx.map(|c| chars[c + 1..i].iter().collect());
                    return Ok((i, expr_str, conversion, fmt_spec));
                }
                depth -= 1;
            }
            ')' | ']' =>
            {
                if depth <= 1
                {
                    return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Unmatched '{ch}' in f-string"))]);
                }
                depth -= 1;
            }
            '!' if depth == 1 && conv_idx.is_none() && colon_idx.is_none() =>
            {
                if chars.get(i + 1) == Some(&'=') { i += 2; continue; }
                conv_idx = Some(i);
            }
            ':' if depth == 1 && colon_idx.is_none() => colon_idx = Some(i),
            _ => {}
        }
        i += 1;
    }
    Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unclosed '{' in f-string")])
}

fn extract_conversion(
    chars: &[char],
    conv_idx: Option<usize>,
    conv_end: usize,
    span: Span,
    filename: &str,
) -> Result<Option<char>, Vec<Diagnostic>>
{
    let Some(ci) = conv_idx else { return Ok(None); };
    let slice = &chars[ci + 1..conv_end];
    match slice
    {
        ['r'] => Ok(Some('r')),
        ['s'] => Ok(Some('s')),
        ['a'] => Ok(Some('a')),
        _ =>
        {
            let bad: String = slice.iter().collect();
            Err(vec![Diagnostic::error(
                filename,
                span.line,
                span.col,
                "TY001",
                format!("Invalid f-string conversion '!{bad}'; expected '!r', '!s', or '!a'"),
            )])
        }
    }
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
