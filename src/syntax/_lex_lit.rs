//! Lexer cursor and numeric literal lexing helpers.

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
        else
        {
            self.col += 1;
        }
        Some(ch)
    }

    pub fn err(&self, line: usize, col: usize, msg: impl Into<String>) -> Diagnostic
    {
        Diagnostic::error(self.filename, line, col, "TY001", msg)
    }
}

/// Lex an integer or floating-point numeric literal.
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
        let after = cur.src[cur.pos + 1..].chars().next();
        if after.is_some_and(|c| c.is_ascii_digit())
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
    let lexeme = cur.src[s_pos..cur.pos].to_string();
    let clean: String = lexeme.chars().filter(|&c| c != '_').collect();
    let span = Span::new(s_line, s_col, cur.line, cur.col);
    let kind = if is_float
    {
        let v: f64 = clean.parse().map_err(|_| cur.err(s_line, s_col, "Invalid float literal"))?;
        TokenKind::Float(v)
    }
    else
    {
        let v: i64 = clean.parse().map_err(|_| cur.err(s_line, s_col, "Invalid int literal"))?;
        TokenKind::Int(v)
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
    let val = i64::from_str_radix(&clean, base)
        .map_err(|_| cur.err(s_line, s_col, "Integer literal overflow"))?;
    let lexeme = cur.src[s_pos..cur.pos].to_string();
    Ok(Token { kind: TokenKind::Int(val), lexeme, span: Span::new(s_line, s_col, cur.line, cur.col) })
}
