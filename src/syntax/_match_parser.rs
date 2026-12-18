//! Structural pattern matching statement parser (`match` / `case`).

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::split_header_and_suite;
use crate::syntax::ast::{MatchCase, Stmt, StmtKind};
use crate::syntax::expr_parser::parse_expr_or_tuple;
use crate::syntax::pattern_parser::parse_case_header;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, Span, Token};

const ASSIGN_OPS: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", ">>=", "<<=", "@=",
];

/// Return true if `line_toks` is a `match <subject>:` header rather than variable/assignment.
pub(super) fn is_match_header(line_toks: &[Token]) -> bool
{
    if line_toks.len() < 3 || line_toks[0].lexeme != "match" || line_toks[1].is_op(":")
    {
        return false;
    }
    let Some(colon_idx) = find_top_level_op(line_toks, &[":"], 0) else { return false; };
    colon_idx > 1 && find_top_level_op(&line_toks[..colon_idx], ASSIGN_OPS, 0).is_none()
}

/// Parse `match <subject>:` and its indented block of `case` clauses.
pub(super) fn parse_match(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (hdr, inline) = split_header_and_suite(line_toks, filename)?;
    if hdr.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected subject expression in match statement")]);
    }
    if !inline.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, inline[0].span.line, inline[0].span.col, "TY001", "match statement requires an indented block of case clauses")]);
    }
    let subject = parse_expr_or_tuple(&hdr[1..], filename, &mut parser.next_id)?;
    parser.expect_indent()?;
    let mut cases = Vec::new();
    while !parser.consume_dedent()
    {
        if parser.at_end()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unexpected end of match block")]);
        }
        if parser.peek_lexeme() != "case"
        {
            let bad = parser.read_logical_line()?;
            return Err(vec![Diagnostic::error(filename, bad[0].span.line, bad[0].span.col, "TY001", "Expected 'case' clause inside match block")]);
        }
        let c_toks = parser.read_logical_line()?.to_vec();
        let c_span = c_toks[0].span;
        let (c_hdr, c_inl) = split_header_and_suite(&c_toks, filename)?;
        let (pattern, guard) = parse_case_header(c_hdr, filename, &mut parser.next_id)?;
        let c_body = parser.parse_suite(&c_inl.to_vec())?;
        let cid = parser.alloc();
        cases.push(MatchCase { id: cid, pattern, guard, body: c_body, span: c_span });
    }
    if cases.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Empty match block; expected at least one case")]);
    }
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::Match { subject, cases } })
}
