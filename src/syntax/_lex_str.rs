//! String, raw string, bytes, and f-string literal lexing helpers.

use crate::diagnostics::Diagnostic;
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
            else if is_bytes
            {
                TokenKind::Bytes(out)
            }
            else
            {
                TokenKind::Str { value: out, is_fstring: false, raw: is_raw }
            };
            return Ok(Token { kind, lexeme, span });
        }
        if is_fstring && cur.peek() == Some('{')
        {
            if cur.starts_with("{{") { cur.advance(); cur.advance(); }
            else { skip_fstring_interp(cur, is_triple, s_line, s_col)?; }
            continue;
        }
        let ch = cur.advance().unwrap_or('\0');
        if ch == '\\' { consume_escape(cur, is_raw, &mut out, s_line, s_col)?; }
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
        if cur.starts_with("\"\"\"") { in_quote = Some("\"\"\""); for _ in 0..3 { cur.advance(); } }
        else if cur.starts_with("'''") { in_quote = Some("'''"); for _ in 0..3 { cur.advance(); } }
        else if ch == '"' { in_quote = Some("\""); cur.advance(); }
        else if ch == '\'' { in_quote = Some("'"); cur.advance(); }
        else
        {
            cur.advance();
            if ch == '{' { depth += 1; }
            else if ch == '}' { depth -= 1; }
        }
    }
    Ok(())
}

/// Unescape a single backslash escape sequence (public within `syntax` for f-strings).
pub(super) fn decode_escape_char(esc: char) -> Option<char>
{
    match esc
    {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        '\\' => Some('\\'),
        '\'' => Some('\''),
        '"' => Some('"'),
        '0' => Some('\0'),
        _ => None,
    }
}

fn consume_escape(
    cur: &mut LexCursor<'_>,
    is_raw: bool,
    out: &mut String,
    s_line: usize,
    s_col: usize,
) -> Result<(), Diagnostic>
{
    let Some(esc) = cur.advance() else
    {
        return Err(cur.err(s_line, s_col, "Unterminated escape sequence"));
    };
    if is_raw { out.push('\\'); out.push(esc); return Ok(()); }
    if esc == '\n' { return Ok(()); }
    if let Some(decoded) = decode_escape_char(esc) { out.push(decoded); return Ok(()); }
    let hex_n = match esc { 'x' => 2, 'u' => 4, 'U' => 8, _ => 0 };
    if hex_n > 0
    {
        let mut hex = String::with_capacity(hex_n);
        for _ in 0..hex_n
        {
            match cur.advance()
            {
                Some(c) if c.is_ascii_hexdigit() => hex.push(c),
                _ => return Err(cur.err(s_line, s_col, "Invalid hex escape in string")),
            }
        }
        let code = u32::from_str_radix(&hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| cur.err(s_line, s_col, "Invalid unicode escape"))?;
        out.push(code);
        return Ok(());
    }
    out.push('\\');
    out.push(esc);
    Ok(())
}
