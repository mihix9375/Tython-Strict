//! F-string interpolation scanner with `{expr=}` debug specifier support.

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;

/// Parsed result of a single `{...}` interpolation inside an f-string.
pub(super) struct ScannedInterp
{
    pub end_idx: usize,
    pub expr_str: String,
    pub debug_prefix: Option<String>,
    pub conversion: Option<char>,
    pub fmt_spec: Option<String>,
}

/// Scan `{...}` starting just after `{`, supporting nested quotes, `:` format specs, and `=`.
pub(super) fn scan_interp(
    chars: &[char],
    start: usize,
    span: Span,
    filename: &str,
) -> Result<ScannedInterp, Vec<Diagnostic>>
{
    let mut depth: usize = 1;
    let mut i = start;
    let mut eq_idx: Option<usize> = None;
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
                    return finish_interp(chars, start, i, eq_idx, conv_idx, colon_idx, span, filename);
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
            '=' if depth == 1 && conv_idx.is_none() && colon_idx.is_none() =>
            {
                if chars.get(i + 1) == Some(&'=') { i += 2; continue; }
                let prev = if i > start { Some(chars[i - 1]) } else { None };
                if matches!(prev, Some('!' | '<' | '>' | ':')) { i += 1; continue; }
                eq_idx = Some(i);
            }
            '!' if depth == 1 && conv_idx.is_none() && colon_idx.is_none() =>
            {
                if chars.get(i + 1) == Some(&'=') { i += 2; continue; }
                conv_idx = Some(i);
            }
            ':' if depth == 1 && colon_idx.is_none() =>
            {
                if chars.get(i + 1) == Some(&'=') { i += 2; continue; }
                colon_idx = Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unclosed '{' in f-string")])
}

#[allow(clippy::too_many_arguments)]
fn finish_interp(
    chars: &[char],
    start: usize,
    end_idx: usize,
    eq_idx: Option<usize>,
    conv_idx: Option<usize>,
    colon_idx: Option<usize>,
    span: Span,
    filename: &str,
) -> Result<ScannedInterp, Vec<Diagnostic>>
{
    let conv_end = colon_idx.unwrap_or(end_idx);
    let mut conversion = extract_conversion(chars, conv_idx, conv_end, span, filename)?;
    let spec_or_end = conv_idx.or(colon_idx).unwrap_or(end_idx);
    let fmt_spec = colon_idx.map(|c| chars[c + 1..end_idx].iter().collect::<String>());
    let (expr_str, debug_prefix) = if let Some(ei) = eq_idx
    {
        if !chars[ei + 1..spec_or_end].iter().all(|c| c.is_whitespace())
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unexpected '=' in f-string expression")]);
        }
        let pref: String = chars[start..spec_or_end].iter().collect();
        if conversion.is_none() && fmt_spec.is_none() { conversion = Some('r'); }
        (chars[start..ei].iter().collect(), Some(pref))
    }
    else
    {
        (chars[start..spec_or_end].iter().collect(), None)
    };
    Ok(ScannedInterp { end_idx, expr_str, debug_prefix, conversion, fmt_spec })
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
