//! Python-compatible indentation lexer for Tython source files.

use crate::diagnostics::Diagnostic;
use crate::syntax::_lex_lit::{lex_number, LexCursor};
use crate::syntax::_lex_str::lex_string;
use crate::syntax::token::{Span, Token, TokenKind};

const THREE_OPS: &[&str] = &["...", "//=", "**=", ">>=", "<<="];
const TWO_OPS: &[&str] = &[
    "->", ":=", "//", "**", "==", "!=", "<=", ">=", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "@=",
];
const ONE_OPS: &[char] = &[
    '=', '|', ':', '?', '.', ',', '@', '(', ')', '[', ']', '{', '}', '+', '-', '*', '/', '%',
    '&', '^', '~', '<', '>', ';',
];

/// Tokenize a Tython source string into a stream ending with `TokenKind::Eof`.
pub fn tokenize(source: &str, filename: &str) -> Result<Vec<Token>, Vec<Diagnostic>>
{
    let norm = source.strip_prefix('\u{FEFF}').unwrap_or(source).replace("\r\n", "\n").replace('\r', "\n");
    crate::syntax::_unicode_name::prewarm_unicode_names(&norm);
    let mut cur = LexCursor { src: &norm, pos: 0, line: 1, col: 1, filename };
    let mut tokens: Vec<Token> = Vec::new();
    let mut indents: Vec<usize> = vec![0];
    let mut brackets: Vec<(char, usize, usize)> = Vec::new();
    let mut at_line_start = true;
    let mut has_line_tokens = false;

    while let Some(ch) = cur.peek()
    {
        if at_line_start
        {
            at_line_start = false;
            if brackets.is_empty()
            {
                if handle_indent(&mut cur, &mut indents, &mut tokens).map_err(|d| vec![d])?
                {
                    at_line_start = true;
                }
                continue;
            }
        }
        if ch == ' ' || ch == '\t' { cur.advance(); continue; }
        if ch == '#'
        {
            while cur.peek().is_some_and(|c| c != '\n') { cur.advance(); }
            continue;
        }
        if ch == '\n'
        {
            let span = Span::point(cur.line, cur.col);
            cur.advance();
            at_line_start = true;
            if brackets.is_empty() && has_line_tokens
            {
                tokens.push(Token { kind: TokenKind::Newline, lexeme: "\n".into(), span });
                has_line_tokens = false;
            }
            continue;
        }
        if ch == '\\'
        {
            let (ln, col) = (cur.line, cur.col);
            cur.advance();
            if cur.peek() == Some('\n') { cur.advance(); continue; }
            return Err(vec![cur.err(ln, col, "Unexpected character after line continuation")]);
        }
        tokens.push(next_token(&mut cur, &mut brackets).map_err(|d| vec![d])?);
        has_line_tokens = true;
    }

    if let Some(&(op, ln, col)) = brackets.first()
    {
        return Err(vec![cur.err(ln, col, format!("Unclosed '{op}'"))]);
    }
    let eof_span = Span::point(cur.line, cur.col);
    if has_line_tokens { tokens.push(Token { kind: TokenKind::Newline, lexeme: "\n".into(), span: eof_span }); }
    while indents.len() > 1
    {
        indents.pop();
        tokens.push(Token { kind: TokenKind::Dedent, lexeme: String::new(), span: eof_span });
    }
    tokens.push(Token { kind: TokenKind::Eof, lexeme: String::new(), span: eof_span });
    Ok(tokens)
}

fn handle_indent(
    cur: &mut LexCursor<'_>,
    indents: &mut Vec<usize>,
    tokens: &mut Vec<Token>,
) -> Result<bool, Diagnostic>
{
    let ln = cur.line;
    let mut indent = 0usize;
    while let Some(c) = cur.peek()
    {
        if c == ' ' { indent += 1; cur.advance(); }
        else if c == '\t' { indent += 8 - (indent % 8); cur.advance(); }
        else { break; }
    }
    match cur.peek()
    {
        None => return Ok(true),
        Some('\n') => { cur.advance(); return Ok(true); }
        Some('#') =>
        {
            while cur.peek().is_some_and(|c| c != '\n') { cur.advance(); }
            if cur.peek() == Some('\n') { cur.advance(); }
            return Ok(true);
        }
        _ => {}
    }
    let top = *indents.last().unwrap_or(&0);
    let span = Span::point(ln, 1);
    if indent > top
    {
        indents.push(indent);
        tokens.push(Token { kind: TokenKind::Indent, lexeme: String::new(), span });
    }
    else if indent < top
    {
        while indent < *indents.last().unwrap_or(&0)
        {
            indents.pop();
            tokens.push(Token { kind: TokenKind::Dedent, lexeme: String::new(), span });
        }
        if *indents.last().unwrap_or(&0) != indent
        {
            return Err(cur.err(ln, 1, "Unindent does not match any outer indentation level"));
        }
    }
    Ok(false)
}

fn next_token(
    cur: &mut LexCursor<'_>,
    brackets: &mut Vec<(char, usize, usize)>,
) -> Result<Token, Diagnostic>
{
    let (s_pos, s_line, s_col) = (cur.pos, cur.line, cur.col);
    let ch = cur.peek().unwrap_or('\0');
    if ch == '"' || ch == '\'' { return lex_string(cur, "", s_pos, s_line, s_col); }
    if crate::syntax::_xid_ident::is_ident_start(ch)
    {
        while cur.peek().is_some_and(crate::syntax::_xid_ident::is_ident_continue) { cur.advance(); }
        let ident = &cur.src[s_pos..cur.pos];
        if matches!(cur.peek(), Some('"' | '\'')) && ident.len() <= 2
            && ident.chars().all(|c| matches!(c.to_ascii_lowercase(), 'r' | 'b' | 'f' | 'u'))
        {
            return lex_string(cur, ident, s_pos, s_line, s_col);
        }
        let lexeme = ident.to_string();
        let span = Span::new(s_line, s_col, cur.line, cur.col);
        return Ok(Token { kind: TokenKind::Ident(lexeme.clone()), lexeme, span });
    }
    if ch.is_ascii_digit()
        || (ch == '.' && cur.src[cur.pos + 1..].chars().next().is_some_and(|c| c.is_ascii_digit()))
    {
        return lex_number(cur);
    }
    for op in THREE_OPS.iter().chain(TWO_OPS.iter())
    {
        if cur.starts_with(op)
        {
            for _ in 0..op.len() { cur.advance(); }
            let span = Span::new(s_line, s_col, cur.line, cur.col);
            return Ok(Token { kind: TokenKind::Op((*op).to_string()), lexeme: (*op).to_string(), span });
        }
    }
    if ONE_OPS.contains(&ch)
    {
        cur.advance();
        match ch
        {
            '(' | '[' | '{' => brackets.push((ch, s_line, s_col)),
            ')' | ']' | '}' =>
            {
                let expected = match ch { ')' => '(', ']' => '[', _ => '{' };
                match brackets.pop()
                {
                    Some((open, _, _)) if open == expected => {}
                    _ => return Err(cur.err(s_line, s_col, format!("Unmatched '{ch}'"))),
                }
            }
            _ => {}
        }
        let lexeme = ch.to_string();
        let span = Span::new(s_line, s_col, cur.line, cur.col);
        return Ok(Token { kind: TokenKind::Op(lexeme.clone()), lexeme, span });
    }
    Err(cur.err(s_line, s_col, format!("Unexpected character '{ch}'")))
}
