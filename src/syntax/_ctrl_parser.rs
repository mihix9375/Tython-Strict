//! Control-flow statement parsers (`if`, `while`, `for`, `try`).

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::split_header_and_suite;
use crate::syntax::_with_parser::is_target_expr;
use crate::syntax::ast::{Expr, Stmt, StmtKind, TryHandler};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, Span, Token};

fn parse_else_suite(parser: &mut Parser<'_>) -> Result<Vec<Stmt>, Vec<Diagnostic>>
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

/// Parse `while cond:`.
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
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::While { test, body } })
}

/// Parse `for target in iter: ... [else: ...]`.
pub(super) fn parse_for(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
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
    Ok(Stmt { id, span, kind: StmtKind::For { target, iter_expr, body, orelse } })
}

/// Parse `try` / `except` / `else` / `finally`.
pub(super) fn parse_try(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (hdr, inline) = split_header_and_suite(line_toks, filename)?;
    if hdr.len() != 1
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid try header")]);
    }
    let body = parser.parse_suite(&inline.to_vec())?;
    let mut handlers = Vec::new();
    while !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "except"
    {
        let h_toks = parser.read_logical_line()?.to_vec();
        let h_span = h_toks[0].span;
        let (h_hdr, h_inl) = split_header_and_suite(&h_toks, filename)?;
        let clause = &h_hdr[1..];
        let (exc_type, name) = if clause.is_empty() { (None, None) }
        else if let Some(as_idx) = find_top_level_op(clause, &["as"], 0)
        {
            if as_idx == 0 || as_idx + 1 != clause.len() - 1 || !clause[clause.len() - 1].is_valid_ident()
            {
                return Err(vec![Diagnostic::error(filename, h_span.line, h_span.col, "TY001", "Invalid except 'as' clause")]);
            }
            let exc = parse_expr(&clause[..as_idx], filename, &mut parser.next_id)?;
            (Some(exc), Some(clause[clause.len() - 1].lexeme.clone()))
        }
        else { (Some(parse_expr(clause, filename, &mut parser.next_id)?), None) };
        let h_body = parser.parse_suite(&h_inl.to_vec())?;
        let hid = parser.alloc();
        handlers.push(TryHandler { id: hid, exc_type, name, body: h_body, span: h_span });
    }
    let orelse = if !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "else"
    {
        if handlers.is_empty()
        {
            let sp = parser.peek_line()?[0].span;
            return Err(vec![Diagnostic::error(filename, sp.line, sp.col, "TY001", "try 'else' requires at least one 'except'")]);
        }
        parse_else_suite(parser)?
    }
    else { Vec::new() };
    let mut finalbody = Vec::new();
    if !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "finally"
    {
        let f_toks = parser.read_logical_line()?.to_vec();
        let (f_hdr, f_inl) = split_header_and_suite(&f_toks, filename)?;
        if f_hdr.len() != 1
        {
            return Err(vec![Diagnostic::error(filename, f_toks[0].span.line, f_toks[0].span.col, "TY001", "Invalid finally syntax")]);
        }
        finalbody = parser.parse_suite(&f_inl.to_vec())?;
    }
    if handlers.is_empty() && finalbody.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "try block requires except or finally")]);
    }
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::Try { body, handlers, orelse, finalbody } })
}
