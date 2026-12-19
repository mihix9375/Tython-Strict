//! Parser for Python `with` statements and shared assignment/deletion target validation.

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::split_header_and_suite;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, WithItem};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_matching_bracket, find_top_level_op, split_top_level, Span, Token};

/// Return `true` if `expr` is a valid assignment, `for`, `with`, or `del` target.
pub(super) fn is_target_expr(expr: &Expr, allow_unpack: bool) -> bool
{
    match &expr.kind
    {
        ExprKind::Name(_) | ExprKind::Attribute { .. } | ExprKind::Subscript { .. } => true,
        ExprKind::Tuple(items) | ExprKind::List(items) if allow_unpack =>
        {
            items.iter().filter(|e| matches!(e.kind, ExprKind::Starred(_))).count() <= 1
                && items.iter().all(|e| is_target_expr(e, true))
        }
        ExprKind::Starred(inner) if allow_unpack => !matches!(inner.kind, ExprKind::Starred(_)) && is_target_expr(inner, true),
        _ => false,
    }
}

/// Parse `with ctx [as tgt], ...:` (including Python 3.10+ parenthesized multi-item `with`).
pub(super) fn parse_with(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
    is_async: bool,
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (hdr, inline) = split_header_and_suite(line_toks, filename)?;
    let raw_clause = &hdr[1..];
    if raw_clause.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected context expression in with statement")]);
    }
    let clause = unwrap_with_parens(raw_clause);
    let mut groups = split_top_level(clause, ",");
    if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
    if groups.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected context expression in with statement")]);
    }
    let mut items = Vec::new();
    for grp in groups
    {
        if grp.is_empty()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Empty item in with statement")]);
        }
        if let Some(as_idx) = find_top_level_op(grp, &["as"], 0)
        {
            if as_idx == 0 || as_idx + 1 >= grp.len()
            {
                return Err(vec![Diagnostic::error(filename, grp[as_idx].span.line, grp[as_idx].span.col, "TY001", "Invalid 'as' clause in with statement")]);
            }
            let context = parse_expr(&grp[..as_idx], filename, &mut parser.next_id)?;
            let target = parse_expr_or_tuple(&grp[as_idx + 1..], filename, &mut parser.next_id)?;
            if !is_target_expr(&target, true)
            {
                return Err(vec![Diagnostic::error(filename, target.span.line, target.span.col, "TY001", "Invalid with target")]);
            }
            items.push(WithItem { context, target: Some(target) });
        }
        else
        {
            let context = parse_expr(grp, filename, &mut parser.next_id)?;
            items.push(WithItem { context, target: None });
        }
    }
    let body = parser.parse_suite(&inline.to_vec())?;
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::With { items, body, is_async } })
}

fn unwrap_with_parens(clause: &[Token]) -> &[Token]
{
    if clause.len() >= 2
        && clause[0].is_op("(")
        && find_matching_bracket(clause, 0) == Some(clause.len() - 1)
    {
        let inner = &clause[1..clause.len() - 1];
        if find_top_level_op(inner, &["as", ","], 0).is_some() { return inner; }
    }
    clause
}
