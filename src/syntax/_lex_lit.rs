//! Lexer cursor and arbitrary-precision numeric literal lexing helpers.

use crate::diagnostics::Diagnostic;
use crate::syntax::token::{Span, Token, TokenKind};

/// Stateful UTF-8 cursor tracking 1-based line and column positions.
pub(super) struct LexCursor<'a>
{
    pub src: &'a str,
    pub pos: usize,
    pub line: usize,
    pub col: usize,
    pub filename: &'a str,
}

impl<'a> LexCursor<'a>
{
    pub fn peek(&self) -> Option<char>
    {
        self.src[self.pos..].chars().next()
    }

    pub fn starts_with(&self, pat: &str) -> bool
    {
        self.src[self.pos..].starts_with(pat)
    }

    pub fn advance(&mut self) -> Option<char>
    {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n'
        {
            self.line += 1;
            self.col = 1;
        }
        else { self.col += 1; }
        Some(ch)
    }

    pub fn err(&self, line: usize, col: usize, msg: impl Into<String>) -> Diagnostic
    {
        Diagnostic::error(self.filename, line, col, "TY001", msg)
    }
}

/// Convert arbitrary-length base-`base` (`2`, `8`, `16`) digit string to canonical base-10 ASCII.
pub(super) fn radix_to_decimal(digits: &str, base: u32) -> String
{
    let mut dec: Vec<u8> = vec![0];
    for ch in digits.chars()
    {
        let Some(d) = ch.to_digit(base) else { continue; };
        let mut carry = d;
        for slot in &mut dec
        {
            let val = u32::from(*slot) * base + carry;
            *slot = (val % 10) as u8;
            carry = val / 10;
        }
        while carry > 0
        {
            dec.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    while dec.len() > 1 && *dec.last().unwrap() == 0 { dec.pop(); }
    dec.into_iter().rev().map(|d| (d + b'0') as char).collect()
}

fn canonical_decimal(clean: &str) -> String
{
    let trimmed = clean.trim_start_matches('0');
    if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() }
}

/// Lex an arbitrary-precision integer or floating-point numeric literal.
pub(super) fn lex_number(cur: &mut LexCursor<'_>) -> Result<Token, Diagnostic>
{
    let (s_pos, s_line, s_col) = (cur.pos, cur.line, cur.col);
    if cur.starts_with("0x") || cur.starts_with("0X") { return lex_radix(cur, 16, s_pos, s_line, s_col); }
    if cur.starts_with("0o") || cur.starts_with("0O") { return lex_radix(cur, 8, s_pos, s_line, s_col); }
    if cur.starts_with("0b") || cur.starts_with("0B") { return lex_radix(cur, 2, s_pos, s_line, s_col); }
    let mut is_float = false;
    while matches!(cur.peek(), Some(c) if c.is_ascii_digit() || c == '_') { cur.advance(); }
    if cur.peek() == Some('.') && !cur.starts_with("...")
    {
        let tail = &cur.src[cur.pos + 1..];
        let after = tail.chars().next();
        let mut ti = tail.chars();
        let starts_exp = matches!(ti.next(), Some('e' | 'E')) && match ti.next()
        {
            Some('+' | '-') => ti.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => c.is_ascii_digit(),
            None => false,
        };
        if after.is_some_and(|c| c.is_ascii_digit())
            || starts_exp
            || !after.is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            is_float = true;
            cur.advance();
            while matches!(cur.peek(), Some(c) if c.is_ascii_digit() || c == '_') { cur.advance(); }
        }
    }
    if matches!(cur.peek(), Some('e' | 'E'))
    {
        is_float = true;
        cur.advance();
        if matches!(cur.peek(), Some('+' | '-')) { cur.advance(); }
        let mut has_exp = false;
        while matches!(cur.peek(), Some(c) if c.is_ascii_digit() || c == '_')
        {
            if cur.peek() != Some('_') { has_exp = true; }
            cur.advance();
        }
        if !has_exp { return Err(cur.err(s_line, s_col, "Invalid exponent in float literal")); }
    }
    let is_complex = matches!(cur.peek(), Some('j' | 'J'));
    if is_complex { cur.advance(); }
    let lexeme = cur.src[s_pos..cur.pos].to_string();
    let raw_num = if is_complex { &lexeme[..lexeme.len() - 1] } else { lexeme.as_str() };
    let clean: String = raw_num.chars().filter(|&c| c != '_').collect();
    let span = Span::new(s_line, s_col, cur.line, cur.col);
    let kind = if is_complex
    {
        let v: f64 = clean.parse().map_err(|_| cur.err(s_line, s_col, "Invalid complex literal"))?;
        TokenKind::Complex(v)
    }
    else if is_float
    {
        let v: f64 = clean.parse().map_err(|_| cur.err(s_line, s_col, "Invalid float literal"))?;
        TokenKind::Float(v)
    }
    else
    {
        if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(cur.err(s_line, s_col, "Invalid int literal"));
        }
        TokenKind::Int(canonical_decimal(&clean))
    };
    Ok(Token { kind, lexeme, span })
}

fn lex_radix(
    cur: &mut LexCursor<'_>,
    base: u32,
    s_pos: usize,
    s_line: usize,
    s_col: usize,
) -> Result<Token, Diagnostic>
{
    cur.advance();
    cur.advance();
    let mut clean = String::new();
    while let Some(c) = cur.peek()
    {
        if c == '_' { cur.advance(); continue; }
        if c.is_digit(base) { clean.push(c); cur.advance(); } else { break; }
    }
    if clean.is_empty() { return Err(cur.err(s_line, s_col, "Invalid numeric literal")); }
    let val = radix_to_decimal(&clean, base);
    let lexeme = cur.src[s_pos..cur.pos].to_string();
    Ok(Token { kind: TokenKind::Int(val), lexeme, span: Span::new(s_line, s_col, cur.line, cur.col) })
}
