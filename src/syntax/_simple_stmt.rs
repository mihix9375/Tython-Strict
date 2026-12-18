//! Simple statement parsers (declarations, imports, assignments, returns, etc.).

use crate::diagnostics::Diagnostic;
use crate::syntax::_import_parser::parse_import;
use crate::syntax::_vis_decl::{parse_type_alias, split_visibility, with_private};
use crate::syntax::ast::{Expr, ExprKind, NodeId, Stmt, StmtKind, VarKind};
use crate::syntax::expr_parser::{parse_expr, parse_expr_or_tuple};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

const ASSIGN_OPS: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", ">>=", "<<=", "@=",
];

fn is_assign_target(expr: &Expr, aug: bool) -> bool
{
    match &expr.kind
    {
        ExprKind::Name(_) | ExprKind::Attribute { .. } | ExprKind::Subscript { .. } => true,
        ExprKind::Tuple(_) | ExprKind::List(_) => !aug,
        _ => false,
    }
}

/// Parse a single non-compound statement.
pub(super) fn parse_simple_stmt(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (vis, toks) = split_visibility(line_toks);
    let is_priv = vis == Some("private");
    let span = line_toks[0].span;
    let kw = toks[0].lexeme.as_str();

    if matches!(kw, "pass" | "break" | "continue")
    {
        if toks.len() != 1
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Unexpected tokens after '{kw}'"))]);
        }
        let kind = match kw { "pass" => StmtKind::Pass, "break" => StmtKind::Break, _ => StmtKind::Continue };
        let id = parser.alloc();
        return Ok(Stmt { id, span, kind });
    }
    if kw == "return"
    {
        let value = if toks.len() == 1 { None } else { Some(parse_expr_or_tuple(&toks[1..], filename, &mut parser.next_id)?) };
        let id = parser.alloc();
        return Ok(Stmt { id, span, kind: StmtKind::Return { value } });
    }
    if kw == "raise"
    {
        let exc = if toks.len() == 1 { None } else { Some(parse_expr(&toks[1..], filename, &mut parser.next_id)?) };
        let id = parser.alloc();
        return Ok(Stmt { id, span, kind: StmtKind::Raise { exc } });
    }
    if matches!(kw, "import" | "from") { return parse_import(toks, filename, span, &mut parser.next_id); }
    if kw == "type" && toks.len() >= 3 && toks[1].is_valid_ident() && matches!(toks[2].lexeme.as_str(), "=" | "[")
    {
        return Ok(with_private(parse_type_alias(toks, filename, span, &mut parser.next_id)?, is_priv));
    }
    if kw == "const" || kw == "let"
    {
        let kind = if kw == "const" { VarKind::Const } else { VarKind::Let };
        return Ok(with_private(parse_var_decl(kind, toks, filename, span, &mut parser.next_id)?, is_priv));
    }
    if toks.len() >= 3 && toks[0].is_valid_ident() && toks[1].is_op(":")
    {
        return Ok(with_private(parse_typed_decl(toks, filename, span, &mut parser.next_id)?, is_priv));
    }
    if let Some(assign_idx) = find_top_level_op(toks, ASSIGN_OPS, 0)
    {
        let op = toks[assign_idx].lexeme.as_str();
        if assign_idx == 0 || assign_idx + 1 >= toks.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment syntax")]);
        }
        let target = if op == "="
        {
            parse_expr_or_tuple(&toks[..assign_idx], filename, &mut parser.next_id)?
        }
        else { parse_expr(&toks[..assign_idx], filename, &mut parser.next_id)? };
        if !is_assign_target(&target, op != "=")
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid assignment target")]);
        }
        let value = if op == "="
        {
            parse_expr_or_tuple(&toks[assign_idx + 1..], filename, &mut parser.next_id)?
        }
        else { parse_expr(&toks[assign_idx + 1..], filename, &mut parser.next_id)? };
        let id = parser.alloc();
        return Ok(Stmt { id, span, kind: StmtKind::Assign { target, value, op: if op == "=" { None } else { Some(op.to_string()) } } });
    }
    let expr = parse_expr_or_tuple(toks, filename, &mut parser.next_id)?;
    let id = parser.alloc();
    Ok(Stmt { id, span: expr.span, kind: StmtKind::ExprStmt(expr) })
}

fn parse_var_decl(
    kind: VarKind,
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let kstr = if kind == VarKind::Const { "const" } else { "let" };
    if toks.len() < 3 || !toks[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid {kstr} declaration"))]);
    }
    let rest = &toks[2..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let before_eq = eq_idx.map_or(rest, |i| &rest[..i]);
    let type_ann = if !before_eq.is_empty()
    {
        if !before_eq[0].is_op(":") || before_eq.len() < 2
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Invalid type annotation in {kstr}"))]);
        }
        Some(parse_type_tokens(&before_eq[1..], filename, next_id)?)
    }
    else { None };
    let value = if let Some(eq_i) = eq_idx
    {
        if eq_i + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", format!("Expected value after '=' in {kstr}"))]);
        }
        Some(parse_expr_or_tuple(&rest[eq_i + 1..], filename, next_id)?)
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
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::VarDecl { kind, name: toks[1].lexeme.clone(), type_ann, value, is_private: false } })
}

fn parse_typed_decl(
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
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
    let value = if let Some(eq_i) = eq_idx
    {
        if eq_i + 1 >= rest.len()
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected value after '='")]);
        }
        Some(parse_expr_or_tuple(&rest[eq_i + 1..], filename, next_id)?)
    }
    else { None };
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::VarDecl { kind: VarKind::Let, name: toks[0].lexeme.clone(), type_ann, value, is_private: false } })
}
