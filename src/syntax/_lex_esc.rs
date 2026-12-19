//! String and bytes escape-sequence decoding helpers (`\a`/`\b`/`\f`/`\v`, octal, hex, `\N{NAME}`).

use crate::diagnostics::Diagnostic;
use crate::syntax::_lex_lit::LexCursor;

/// Decode a single-character backslash escape sequence.
pub(super) fn decode_escape_char(esc: char) -> Option<char>
{
    match esc
    {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'a' => Some('\x07'),
        'b' => Some('\x08'),
        'f' => Some('\x0C'),
        'v' => Some('\x0B'),
        '\\' => Some('\\'),
        '\'' => Some('\''),
        '"' => Some('"'),
        _ => None,
    }
}

/// Consume and decode an escape sequence following `\` in a string or bytes literal.
pub(super) fn consume_escape(
    cur: &mut LexCursor<'_>,
    is_raw: bool,
    is_bytes: bool,
    out: &mut String,
    has_named_unicode: &mut bool,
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
    if ('0'..='7').contains(&esc)
    {
        let mut oct = String::with_capacity(3);
        oct.push(esc);
        for _ in 0..2
        {
            if matches!(cur.peek(), Some('0'..='7')) { oct.push(cur.advance().unwrap()); }
            else { break; }
        }
        let raw = u32::from_str_radix(&oct, 8).unwrap_or(0);
        let code = if is_bytes { raw & 0xFF } else { raw };
        if let Some(ch) = char::from_u32(code) { out.push(ch); }
        return Ok(());
    }
    if !is_bytes && esc == 'N' { return consume_named_unicode(cur, out, has_named_unicode, s_line, s_col); }
    let hex_n = match esc { 'x' => 2, 'u' if !is_bytes => 4, 'U' if !is_bytes => 8, _ => 0 };
    if hex_n > 0 { return consume_hex_escape(cur, hex_n, out, s_line, s_col); }
    out.push('\\');
    out.push(esc);
    Ok(())
}

fn consume_named_unicode(
    cur: &mut LexCursor<'_>,
    out: &mut String,
    has_named_unicode: &mut bool,
    s_line: usize,
    s_col: usize,
) -> Result<(), Diagnostic>
{
    if cur.advance() != Some('{')
    {
        return Err(cur.err(s_line, s_col, "Malformed \\N character escape: expected '{'"));
    }
    let mut name = String::new();
    loop
    {
        match cur.advance()
        {
            Some('}') => break,
            Some('\n') | None =>
            {
                return Err(cur.err(s_line, s_col, "Unterminated \\N{...} unicode escape"));
            }
            Some(c) => name.push(c),
        }
    }
    let valid = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-');
    if !valid
    {
        return Err(cur.err(s_line, s_col, format!("Invalid Unicode character name in \\N{{{name}}}")));
    }
    *has_named_unicode = true;
    out.push_str("\\N{");
    out.push_str(&name);
    out.push('}');
    Ok(())
}

fn consume_hex_escape(
    cur: &mut LexCursor<'_>,
    hex_n: usize,
    out: &mut String,
    s_line: usize,
    s_col: usize,
) -> Result<(), Diagnostic>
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
    Ok(())
}

/// Decode a backslash escape inside an f-string literal segment, preserving `\N{NAME}`.
pub(super) fn decode_fstr_escape(chars: &[char], i: usize, lit: &mut String) -> usize
{
    let next = chars[i + 1];
    if next == '\n' { return i + 2; }
    if let Some(dec) = decode_escape_char(next) { lit.push(dec); return i + 2; }
    if ('0'..='7').contains(&next)
    {
        let mut oct = String::with_capacity(3);
        let mut j = i + 1;
        while j < chars.len() && oct.len() < 3 && ('0'..='7').contains(&chars[j])
        {
            oct.push(chars[j]);
            j += 1;
        }
        let code = u32::from_str_radix(&oct, 8).unwrap_or(0);
        if let Some(c) = char::from_u32(code) { lit.push(c); }
        return j;
    }
    let hex_n = match next { 'x' => 2, 'u' => 4, 'U' => 8, _ => 0 };
    if hex_n > 0 && i + 2 + hex_n <= chars.len()
    {
        let hex: String = chars[i + 2..i + 2 + hex_n].iter().collect();
        if hex.chars().all(|c| c.is_ascii_hexdigit())
        {
            if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) { lit.push(ch); return i + 2 + hex_n; }
        }
    }
    if next == 'N' && chars.get(i + 2) == Some(&'{')
    {
        if let Some(rel) = chars[i + 3..].iter().position(|&c| c == '}')
        {
            let end = i + 3 + rel;
            for &c in &chars[i..=end] { lit.push(c); }
            return end + 1;
        }
    }
    lit.push('\\');
    lit.push(next);
    i + 2
}

/// Strip outer Python string quotes (and any prefix) from a raw string token lexeme.
pub(super) fn strip_py_quotes(lexeme: &str) -> String
{
    let start = lexeme.find(['"', '\'']).unwrap_or(0);
    let body = &lexeme[start..];
    for q in ["\"\"\"", "'''", "\"", "'"]
    {
        if body.len() >= 2 * q.len() && body.starts_with(q) && body.ends_with(q)
        {
            return body[q.len()..body.len() - q.len()].to_string();
        }
    }
    body.to_string()
}
