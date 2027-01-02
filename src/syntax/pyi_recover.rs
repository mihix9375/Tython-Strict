//! Fault-tolerant `.pyi` parser that skips broken lines/blocks instead of dropping the module (`#288`).

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{ModuleNode, Stmt};
use crate::syntax::lexer::tokenize;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::TokenKind;

/// Parse a `.pyi` stub source tolerating individual unsupported lines or class blocks.
pub fn parse_pyi_tolerant(source: &str, filename: &str) -> (ModuleNode, Vec<Diagnostic>)
{
    let mut src = source.to_string();
    let mut diags = Vec::new();
    let tokens = loop
    {
        match tokenize(&src, filename)
        {
            Ok(ts) => break ts,
            Err(es) =>
            {
                let line_no = es.first().map_or(0, |d| d.line);
                diags.extend(es);
                if line_no == 0 || !blank_line(&mut src, line_no) || diags.len() > 16
                {
                    return (ModuleNode { body: Vec::new() }, diags);
                }
            }
        }
    };
    let mut parser = Parser::new(&tokens, filename);
    let mut body: Vec<Stmt> = Vec::new();
    while !parser.at_end()
    {
        let start_pos = parser.pos;
        match parser.parse_stmts()
        {
            Ok(ss) => body.extend(ss),
            Err(es) =>
            {
                diags.extend(es);
                skip_failed_item(&mut parser, start_pos);
            }
        }
    }
    (ModuleNode { body }, diags)
}

fn blank_line(src: &mut String, line_no: usize) -> bool
{
    let mut lines: Vec<&str> = src.lines().collect();
    if line_no == 0 || line_no > lines.len() { return false; }
    let idx = line_no - 1;
    let indent: String = lines[idx].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let replacement = format!("{indent}pass");
    if lines[idx] == replacement { return false; }
    lines[idx] = "# skipped";
    let mut out = lines.join("\n");
    out.push('\n');
    *src = out;
    true
}

fn skip_failed_item(parser: &mut Parser<'_>, start_pos: usize)
{
    if parser.pos == start_pos
    {
        while !parser.at_end() && !matches!(parser.tokens[parser.pos].kind, TokenKind::Newline | TokenKind::Eof)
        {
            parser.pos += 1;
        }
        if parser.pos < parser.tokens.len() && matches!(parser.tokens[parser.pos].kind, TokenKind::Newline)
        {
            parser.pos += 1;
        }
    }
    let mut depth = 0usize;
    while !parser.at_end()
    {
        match parser.tokens[parser.pos].kind
        {
            TokenKind::Indent => { depth += 1; parser.pos += 1; }
            TokenKind::Dedent if depth > 0 => { depth -= 1; parser.pos += 1; }
            TokenKind::Dedent => { parser.pos += 1; break; }
            _ if depth > 0 => { parser.pos += 1; }
            _ => break,
        }
    }
}
