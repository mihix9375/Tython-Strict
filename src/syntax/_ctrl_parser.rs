//! Control-flow statement parsers (`if`, `while`, `for`, `try`).

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::split_header_and_suite;
use crate::syntax::_with_parser::is_target_expr;
use crate::syntax::ast::{Expr, Stmt, StmtKind};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, Span, Token};

pub(super) fn parse_else_suite(parser: &mut Parser<'_>) -> Result<Vec<Stmt>, Vec<Diagnostic>>
{
    let el_toks = parser.read_logical_line()?.to_vec();
    let (el_hdr, el_inl) = split_header_and_suite(&el_toks, parser.filename)?;
    if el_hdr.len() != 1
    {
        return Err(vec![Diagnostic::error(parser.filename, el_toks[0].span.line, el_toks[0].span.col, "TY001", "Invalid else syntax")]);
    }
    parser.parse_suite(&el_inl.to_vec())
}

/// Parse `if` / `elif` / `else` into nested `StmtKind::If` nodes.
pub(super) fn parse_if(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (hdr, inline) = split_header_and_suite(line_toks, filename)?;
    if hdr.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected condition in if statement")]);
    }
    let test = parse_expr(&hdr[1..], filename, &mut parser.next_id)?;
    let body = parser.parse_suite(&inline.to_vec())?;
    let orelse = if !parser.at_end() && !parser.at_dedent()
        && matches!(parser.peek_lexeme(), "elif" | "else")
    {
        parse_if_tail(parser)?
    }
    else { Vec::new() };
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::If { test, body, orelse } })
}

fn parse_if_tail(parser: &mut Parser<'_>) -> Result<Vec<Stmt>, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let mut elifs: Vec<(Span, Expr, Vec<Stmt>)> = Vec::new();
    while !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "elif"
    {
        let e_toks = parser.read_logical_line()?.to_vec();
        let e_span = e_toks[0].span;
        let (e_hdr, e_inl) = split_header_and_suite(&e_toks, filename)?;
        if e_hdr.len() < 2
        {
            return Err(vec![Diagnostic::error(filename, e_span.line, e_span.col, "TY001", "Expected condition in elif")]);
        }
        let e_test = parse_expr(&e_hdr[1..], filename, &mut parser.next_id)?;
        let e_body = parser.parse_suite(&e_inl.to_vec())?;
        elifs.push((e_span, e_test, e_body));
    }
    let mut orelse = if !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "else"
    {
        parse_else_suite(parser)?
    }
    else { Vec::new() };
    for (e_span, e_test, e_body) in elifs.into_iter().rev()
    {
        let id = parser.alloc();
        orelse = vec![Stmt { id, span: e_span, kind: StmtKind::If { test: e_test, body: e_body, orelse } }];
    }
    Ok(orelse)
}

/// Parse `while cond: ... [else: ...]`.
pub(super) fn parse_while(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let (hdr, inline) = split_header_and_suite(line_toks, parser.filename)?;
    if hdr.len() < 2
    {
        return Err(vec![Diagnostic::error(parser.filename, span.line, span.col, "TY001", "Expected condition in while loop")]);
    }
    let test = parse_expr(&hdr[1..], parser.filename, &mut parser.next_id)?;
    let body = parser.parse_suite(&inline.to_vec())?;
    let orelse = if !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "else"
    {
        parse_else_suite(parser)?
    }
    else { Vec::new() };
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::While { test, body, orelse } })
}

/// Parse `for target in iter: ... [else: ...]`.
pub(super) fn parse_for(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    is_async: bool,
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (hdr, inline) = split_header_and_suite(line_toks, filename)?;
    let clause = &hdr[1..];
    let Some(in_idx) = find_top_level_op(clause, &["in"], 0) else
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid for-loop header")]);
    };
    if in_idx == 0 || in_idx + 1 >= clause.len()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid for-loop header")]);
    }
    let target = parse_expr_or_tuple(&clause[..in_idx], filename, &mut parser.next_id)?;
    if !is_target_expr(&target, true)
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid for-loop target")]);
    }
    let iter_expr = parse_expr_or_tuple(&clause[in_idx + 1..], filename, &mut parser.next_id)?;
    let body = parser.parse_suite(&inline.to_vec())?;
    let orelse = if !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "else"
    {
        parse_else_suite(parser)?
    }
    else { Vec::new() };
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::For { target, iter_expr, body, orelse, is_async } })
}
