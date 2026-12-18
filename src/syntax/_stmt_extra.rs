//! Parsers for `assert`, `del`, `global`, `nonlocal`, `raise ... from`, and chained assignment.

use crate::diagnostics::Diagnostic;
use crate::syntax::_with_parser::is_target_expr;
use crate::syntax::ast::{NodeId, Stmt, StmtKind};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::token::{find_top_level_op, split_top_level, Span, Token};

/// Parse `raise [exc [from cause]]`.
pub(super) fn parse_raise(
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let (exc, cause) = if toks.len() == 1 { (None, None) }
    else
    {
        let rest = &toks[1..];
        if let Some(from_i) = find_top_level_op(rest, &["from"], 0)
        {
            if from_i == 0 || from_i + 1 >= rest.len()
            {
                return Err(vec![Diagnostic::error(filename, rest[from_i].span.line, rest[from_i].span.col, "TY001", "Invalid 'raise ... from ...' syntax")]);
            }
            let e = parse_expr(&rest[..from_i], filename, next_id)?;
            let c = parse_expr(&rest[from_i + 1..], filename, next_id)?;
            (Some(e), Some(c))
        }
        else { (Some(parse_expr(rest, filename, next_id)?), None) }
    };
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::Raise { exc, cause } })
}

/// Parse `assert test [, msg]`.
pub(super) fn parse_assert(
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    if toks.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected condition in assert statement")]);
    }
    let rest = &toks[1..];
    let (test, msg) = if let Some(ci) = find_top_level_op(rest, &[","], 0)
    {
        if ci == 0 || ci + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assert statement syntax")]);
        }
        (parse_expr(&rest[..ci], filename, next_id)?, Some(parse_expr_or_tuple(&rest[ci + 1..], filename, next_id)?))
    }
    else { (parse_expr(rest, filename, next_id)?, None) };
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::Assert { test, msg } })
}

/// Parse `del target [, target2, ...]`.
pub(super) fn parse_del(
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    if toks.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected target in del statement")]);
    }
    let mut groups = split_top_level(&toks[1..], ",");
    if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
    if groups.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected target in del statement")]);
    }
    let mut targets = Vec::new();
    for grp in groups
    {
        if grp.is_empty() { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Empty target in del statement")]); }
        let tgt = parse_expr(grp, filename, next_id)?;
        if !is_target_expr(&tgt, true)
        {
            return Err(vec![Diagnostic::error(filename, tgt.span.line, tgt.span.col, "TY001", "Invalid del target")]);
        }
        targets.push(tgt);
    }
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::Del { targets } })
}

/// Parse `global x, y` or `nonlocal x, y`.
pub(super) fn parse_scope_names(
    kw: &str,
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    if toks.len() < 2
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Expected identifier in {kw} statement"))]);
    }
    let mut names = Vec::new();
    for grp in split_top_level(&toks[1..], ",")
    {
        if grp.len() != 1 || !grp[0].is_valid_ident()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Expected identifier in {kw} statement"))]);
        }
        names.push(grp[0].lexeme.clone());
    }
    let id = *next_id;
    *next_id += 1;
    let kind = if kw == "global" { StmtKind::Global(names) } else { StmtKind::Nonlocal(names) };
    Ok(Stmt { id, span, kind })
}

/// Parse single assignment (`a = 1`, `a += 1`) or chained assignment (`a = b = 1`).
pub(super) fn parse_assign_or_chain(
    toks: &[Token],
    assign_idx: usize,
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let op = toks[assign_idx].lexeme.as_str();
    if assign_idx == 0 || assign_idx + 1 >= toks.len()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment syntax")]);
    }
    if op == "="
    {
        let parts = split_top_level(toks, "=");
        if parts.len() >= 3
        {
            let mut targets = Vec::new();
            for p in &parts[..parts.len() - 1]
            {
                if p.is_empty() { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment syntax")]); }
                let t = parse_expr_or_tuple(p, filename, next_id)?;
                if !is_target_expr(&t, true) { return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Invalid assignment target")]); }
                targets.push(t);
            }
            let rhs = parts[parts.len() - 1];
            if rhs.is_empty() { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment syntax")]); }
            let value = parse_expr_or_tuple(rhs, filename, next_id)?;
            let id = *next_id;
            *next_id += 1;
            return Ok(Stmt { id, span, kind: StmtKind::AssignChain { targets, value } });
        }
    }
    let target = if op == "=" { parse_expr_or_tuple(&toks[..assign_idx], filename, next_id)? }
    else { parse_expr(&toks[..assign_idx], filename, next_id)? };
    if !is_target_expr(&target, op == "=")
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment target")]);
    }
    let value = if op == "=" { parse_expr_or_tuple(&toks[assign_idx + 1..], filename, next_id)? }
    else { parse_expr(&toks[assign_idx + 1..], filename, next_id)? };
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::Assign { target, value, op: if op == "=" { None } else { Some(op.to_string()) } } })
}
