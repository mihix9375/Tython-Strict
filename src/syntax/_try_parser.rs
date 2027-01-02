//! Parser for `try` / `except` / `else` / `finally` statements.

use crate::diagnostics::Diagnostic;
use crate::syntax::_ctrl_parser::parse_else_suite;
use crate::syntax::_vis_decl::split_header_and_suite;
use crate::syntax::ast::{Stmt, StmtKind, TryHandler};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, Span, Token};

/// Parse `try` / `except` / `except*` / `else` / `finally`.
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
    let mut handlers: Vec<TryHandler> = Vec::new();
    let (mut saw_star, mut saw_plain) = (false, false);
    while !parser.at_end() && !parser.at_dedent() && parser.peek_lexeme() == "except"
    {
        let h_toks = parser.read_logical_line()?.to_vec();
        let h_span = h_toks[0].span;
        let (h_hdr, h_inl) = split_header_and_suite(&h_toks, filename)?;
        let (is_star, clause) = if h_hdr.get(1).is_some_and(|t| t.is_op("*")) { (true, &h_hdr[2..]) } else { (false, &h_hdr[1..]) };
        if is_star { saw_star = true; } else { saw_plain = true; }
        if saw_star && saw_plain
        {
            return Err(vec![Diagnostic::error(filename, h_span.line, h_span.col, "TY001", "cannot have both 'except' and 'except*' on the same 'try'")]);
        }
        if is_star && clause.is_empty()
        {
            return Err(vec![Diagnostic::error(filename, h_span.line, h_span.col, "TY001", "except* requires an exception type")]);
        }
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
        else { (Some(parse_expr_or_tuple(clause, filename, &mut parser.next_id)?), None) };
        let h_body = parser.parse_suite(&h_inl.to_vec())?;
        let hid = parser.alloc();
        handlers.push(TryHandler { id: hid, exc_type, name, body: h_body, is_star, span: h_span });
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
