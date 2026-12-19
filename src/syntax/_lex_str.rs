//! String, raw string, bytes, and f-string literal lexing helpers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_lex_esc::consume_escape;
use crate::syntax::_lex_lit::LexCursor;
use crate::syntax::token::{Span, Token, TokenKind};

/// Lex a string, raw string, bytes literal, or f-string starting at `(s_line, s_col)`.
pub(super) fn lex_string(
    cur: &mut LexCursor<'_>,
    prefix: &str,
    s_pos: usize,
    s_line: usize,
    s_col: usize,
) -> Result<Token, Diagnostic>
{
    let low = prefix.to_ascii_lowercase();
    let is_raw = low.contains('r');
    let is_bytes = low.contains('b');
    let is_fstring = low.contains('f');
    if (is_bytes && is_fstring) || !low.chars().all(|c| matches!(c, 'r' | 'b' | 'f' | 'u'))
    {
        return Err(cur.err(s_line, s_col, format!("Invalid string prefix '{prefix}'")));
    }
    let q = cur.peek().unwrap_or('"');
    let triple_pat = if q == '"' { "\"\"\"" } else { "'''" };
    let is_triple = cur.starts_with(triple_pat);
    let close_pat = if is_triple { triple_pat } else if q == '"' { "\"" } else { "'" };
    for _ in 0..close_pat.len() { cur.advance(); }

    let inner_start = cur.pos;
    let mut out = String::new();
    let mut has_named_unicode = false;
    loop
    {
        if cur.peek().is_none() || (!is_triple && cur.peek() == Some('\n'))
        {
            return Err(cur.err(s_line, s_col, "Unterminated string literal"));
        }
        if cur.starts_with(close_pat)
        {
            let inner_end = cur.pos;
            for _ in 0..close_pat.len() { cur.advance(); }
            let lexeme = cur.src[s_pos..cur.pos].to_string();
            let span = Span::new(s_line, s_col, cur.line, cur.col);
            let kind = if is_fstring
            {
                let value = cur.src[inner_start..inner_end].to_string();
                TokenKind::Str { value, is_fstring: true, raw: is_raw }
            }
            else if is_bytes { TokenKind::Bytes(out) }
            else if has_named_unicode { TokenKind::RawPyStr(lexeme.clone()) }
            else { TokenKind::Str { value: out, is_fstring: false, raw: is_raw } };
            return Ok(Token { kind, lexeme, span });
        }
        if is_fstring && cur.peek() == Some('{')
        {
            if cur.starts_with("{{") { cur.advance(); cur.advance(); }
            else { skip_fstring_interp(cur, is_triple, s_line, s_col)?; }
            continue;
        }
        let ch = cur.advance().unwrap_or('\0');
        if ch == '\\'
        {
            if is_fstring && matches!(cur.peek(), Some('{' | '}')) { continue; }
            consume_escape(cur, is_raw, is_bytes, &mut out, &mut has_named_unicode, s_line, s_col)?;
        }
        else if !is_fstring { out.push(ch); }
    }
}

fn skip_fstring_interp(
    cur: &mut LexCursor<'_>,
    is_triple: bool,
    s_line: usize,
    s_col: usize,
) -> Result<(), Diagnostic>
{
    cur.advance();
    let mut depth: usize = 1;
    let mut in_fmt_spec = false;
    let mut in_quote: Option<&str> = None;
    while depth > 0
    {
        let Some(ch) = cur.peek() else
        {
            return Err(cur.err(s_line, s_col, "Unterminated f-string interpolation"));
        };
        if !is_triple && ch == '\n' && in_quote.is_none()
        {
            return Err(cur.err(s_line, s_col, "Unterminated f-string literal"));
        }
        if let Some(q) = in_quote
        {
            if ch == '\\' { cur.advance(); cur.advance(); continue; }
            if cur.starts_with(q)
            {
                for _ in 0..q.len() { cur.advance(); }
                in_quote = None;
                continue;
            }
            cur.advance();
            continue;
        }
        let allow_q = !in_fmt_spec || depth > 1;
        if allow_q && cur.starts_with("\"\"\"") { in_quote = Some("\"\"\""); for _ in 0..3 { cur.advance(); } }
        else if allow_q && cur.starts_with("'''") { in_quote = Some("'''"); for _ in 0..3 { cur.advance(); } }
        else if allow_q && ch == '"' { in_quote = Some("\""); cur.advance(); }
        else if allow_q && ch == '\'' { in_quote = Some("'"); cur.advance(); }
        else
        {
            if depth == 1 && ch == ':' && !cur.starts_with(":=") { in_fmt_spec = true; }
            cur.advance();
            if matches!(ch, '{' | '(' | '[') { depth += 1; }
            else if matches!(ch, '}' | ')' | ']') { depth -= 1; }
        }
    }
    Ok(())
}
