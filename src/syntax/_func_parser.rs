//! Function parameter and function definition parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::{parse_opt_type_params, split_header_and_suite};
use crate::syntax::ast::{Expr, NodeId, ParamNode, Stmt, StmtKind};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_matching_bracket, find_top_level_op, split_top_level, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

/// Parse function or method parameters inside `(...)`.
pub(super) fn parse_params(
    tokens: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<Vec<ParamNode>, Vec<Diagnostic>>
{
    if tokens.is_empty() { return Ok(Vec::new()); }
    let mut groups = split_top_level(tokens, ",");
    if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
    let mut params = Vec::new();
    for grp in groups
    {
        if grp.is_empty()
        {
            return Err(vec![Diagnostic::error(filename, tokens[0].span.line, tokens[0].span.col, "TY001", "Empty parameter")]);
        }
        if grp.len() == 1 && matches!(grp[0].lexeme.as_str(), "/" | "*") { continue; }
        let p_span = grp[0].span;
        let pos = if matches!(grp[0].lexeme.as_str(), "*" | "**") { 1 } else { 0 };
        let prefix = if pos == 1 { grp[0].lexeme.as_str() } else { "" };
        if pos >= grp.len() || !grp[pos].is_valid_ident()
        {
            return Err(vec![Diagnostic::error(filename, p_span.line, p_span.col, "TY001", "Expected parameter name")]);
        }
        let p_name = format!("{prefix}{}", grp[pos].lexeme);
        let rest = &grp[pos + 1..];
        let eq_idx = find_top_level_op(rest, &["="], 0);
        let before_eq = eq_idx.map_or(rest, |i| &rest[..i]);
        let col_idx = find_top_level_op(before_eq, &[":"], 0);
        if col_idx.is_some_and(|i| i != 0) || (col_idx.is_none() && !before_eq.is_empty())
        {
            return Err(vec![Diagnostic::error(filename, p_span.line, p_span.col, "TY001", format!("Invalid parameter syntax near '{p_name}'"))]);
        }
        let type_ann = if col_idx.is_some()
        {
            if before_eq.len() < 2
            {
                return Err(vec![Diagnostic::error(filename, p_span.line, p_span.col, "TY001", format!("Missing type annotation for '{p_name}'"))]);
            }
            Some(parse_type_tokens(&before_eq[1..], filename, next_id)?)
        }
        else { None };
        let default = if let Some(eq_i) = eq_idx
        {
            if eq_i + 1 >= rest.len()
            {
                return Err(vec![Diagnostic::error(filename, p_span.line, p_span.col, "TY001", format!("Missing default value for '{p_name}'"))]);
            }
            Some(parse_expr(&rest[eq_i + 1..], filename, next_id)?)
        }
        else { None };
        let id = *next_id;
        *next_id += 1;
        params.push(ParamNode { id, name: p_name, type_ann, default, span: p_span.to(grp[grp.len() - 1].span) });
    }
    Ok(params)
}

/// Parse `def name[T](...) -> Ret:` into a `StmtKind::FuncDef`.
pub(super) fn parse_func_def(
    parser: &mut Parser<'_>,
    line_tokens: &[Token],
    decorators: Vec<Expr>,
    is_async: bool,
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (header, inline) = split_header_and_suite(line_tokens, filename)?;
    if header.len() < 2 || !header[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected function name")]);
    }
    let name = header[1].lexeme.clone();
    let (type_params, idx) = parse_opt_type_params(header, 2, filename)?;
    if idx >= header.len() || !header[idx].is_op("(")
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected '(' in function definition")]);
    }
    let Some(close_p) = find_matching_bracket(header, idx) else
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unclosed '(' in function parameters")]);
    };
    let params = parse_params(&header[idx + 1..close_p], filename, &mut parser.next_id)?;
    let ret_idx = close_p + 1;
    let ret = if ret_idx < header.len()
    {
        if !header[ret_idx].is_op("->") || ret_idx + 1 >= header.len()
        {
            let t = &header[ret_idx];
            return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Invalid return syntax")]);
        }
        Some(parse_type_tokens(&header[ret_idx + 1..], filename, &mut parser.next_id)?)
    }
    else { None };

    let inline_owned = inline.to_vec();
    let body = parser.parse_suite(&inline_owned)?;
    let end_span = body.last().map_or(span, |s| s.span);
    let id = parser.alloc();
    Ok(Stmt
    {
        id,
        span: span.to(end_span),
        kind: StmtKind::FuncDef
        {
            name,
            type_params,
            params,
            ret,
            body,
            decorators,
            is_async,
            is_private: false,
        },
    })
}
