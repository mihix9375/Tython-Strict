//! Variable declaration (`const`/`let`), destructuring `VarUnpack`, and `AnnAssign` parsers (`#280`, `#283`).

use crate::diagnostics::Diagnostic;
use crate::syntax::_with_parser::is_target_expr;
use crate::syntax::ast::{ExprKind, NodeId, Stmt, StmtKind, VarKind};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::token::{find_top_level_op, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

fn validate_unpack_target(target: &crate::syntax::ast::Expr) -> bool
{
    matches!(&target.kind, ExprKind::Tuple(_) | ExprKind::List(_)) && is_target_expr(target, true)
}

/// Parse `const`/`let` single declaration or destructuring declaration (`const a, b = ...`, `let (a, *r) = ...`).
pub(super) fn parse_var_decl(
    kind: VarKind, toks: &[Token], filename: &str, span: Span, next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let kstr = if kind == VarKind::Const { "const" } else { "let" };
    if toks.len() < 3
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid {kstr} declaration"))]);
    }
    let rest = &toks[1..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let lhs = eq_idx.map_or(rest, |i| &rest[..i]);
    let has_unpack_shape = lhs.len() >= 2
        && (find_top_level_op(lhs, &[","], 0).is_some()
            || (lhs[0].is_op("(") || lhs[0].is_op("[")) && eq_idx.is_some());
    if has_unpack_shape && find_top_level_op(lhs, &[":"], 0).is_none()
    {
        let Some(eq_i) = eq_idx else
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("{kstr} unpacking declaration requires an initializer"))]);
        };
        if eq_i + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Expected value after '=' in {kstr}"))]);
        }
        let target = parse_expr_or_tuple(lhs, filename, next_id)?;
        if !validate_unpack_target(&target)
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid unpacking target in {kstr}"))]);
        }
        let value = parse_expr_or_tuple(&rest[eq_i + 1..], filename, next_id)?;
        let id = *next_id; *next_id += 1;
        return Ok(Stmt { id, span, kind: StmtKind::VarUnpack { kind, target, value, is_private: false } });
    }
    if !toks[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid {kstr} declaration"))]);
    }
    let decl_rest = &toks[2..];
    let eq_i2 = find_top_level_op(decl_rest, &["="], 0);
    let before_eq = eq_i2.map_or(decl_rest, |i| &decl_rest[..i]);
    let type_ann = if !before_eq.is_empty()
    {
        if !before_eq[0].is_op(":") || before_eq.len() < 2
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid type annotation in {kstr}"))]);
        }
        Some(parse_type_tokens(&before_eq[1..], filename, next_id)?)
    }
    else { None };
    let value = if let Some(ei) = eq_i2
    {
        if ei + 1 >= decl_rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Expected value after '=' in {kstr}"))]);
        }
        Some(parse_expr_or_tuple(&decl_rest[ei + 1..], filename, next_id)?)
    }
    else { None };
    if kind == VarKind::Const && value.is_none()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "const declaration requires an initializer")]);
    }
    if type_ann.is_none() && value.is_none()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "let declaration requires a type or initializer")]);
    }
    let id = *next_id; *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::VarDecl { kind, name: toks[1].lexeme.clone(), type_ann, value, is_private: false } })
}

/// Parse `name: Type [= value]` into a `StmtKind::VarDecl`.
pub(super) fn parse_typed_decl(
    toks: &[Token], filename: &str, span: Span, next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let rest = &toks[2..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let ann_toks = eq_idx.map_or(rest, |i| &rest[..i]);
    if ann_toks.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected type annotation after ':'")]);
    }
    let type_ann = Some(parse_type_tokens(ann_toks, filename, next_id)?);
    let value = if let Some(ei) = eq_idx
    {
        if ei + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected value after '='")]);
        }
        Some(parse_expr_or_tuple(&rest[ei + 1..], filename, next_id)?)
    }
    else { None };
    let id = *next_id; *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::VarDecl { kind: VarKind::Let, name: toks[0].lexeme.clone(), type_ann, value, is_private: false } })
}

/// Parse `self.x: Type [= value]` or `d[k]: Type [= value]` into `StmtKind::AnnAssign`.
pub(super) fn parse_ann_assign(
    toks: &[Token], colon_idx: usize, filename: &str, span: Span, next_id: &mut NodeId,
) -> Result<Option<Stmt>, Vec<Diagnostic>>
{
    let lhs = &toks[..colon_idx];
    if lhs.iter().any(|t| matches!(t.lexeme.as_str(), "lambda" | "if" | "else")) { return Ok(None); }
    let Ok(target) = parse_expr(lhs, filename, next_id) else { return Ok(None); };
    if !matches!(&target.kind, ExprKind::Attribute { .. } | ExprKind::Subscript { .. }) { return Ok(None); }
    let rest = &toks[colon_idx + 1..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let ann_toks = eq_idx.map_or(rest, |i| &rest[..i]);
    if ann_toks.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected type annotation after ':'")]);
    }
    let type_ann = parse_type_tokens(ann_toks, filename, next_id)?;
    let value = if let Some(ei) = eq_idx
    {
        if ei + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected value after '='")]);
        }
        Some(parse_expr_or_tuple(&rest[ei + 1..], filename, next_id)?)
    }
    else { None };
    let id = *next_id; *next_id += 1;
    Ok(Some(Stmt { id, span, kind: StmtKind::AnnAssign { target, type_ann, value } }))
}
