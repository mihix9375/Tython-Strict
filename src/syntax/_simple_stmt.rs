//! Simple statement parsers (declarations, imports, assignments, returns, assert, del, etc.).

use crate::diagnostics::Diagnostic;
use crate::syntax::_import_parser::parse_import;
use crate::syntax::_vis_decl::{parse_type_alias, split_visibility, with_private};
use crate::syntax::_stmt_extra::{
    parse_assert, parse_assign_or_chain, parse_del, parse_raise, parse_scope_names,
};
use crate::syntax::ast::{NodeId, Stmt, StmtKind, VarKind};
use crate::syntax::expr_parser::parse_expr_or_tuple;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_top_level_op, split_top_level, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

const ASSIGN_OPS: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", ">>=", "<<=", "@=",
];

/// Parse one or more `;`-separated simple statements from a single logical line.
pub(super) fn parse_simple_stmts(
    parser: &mut Parser<'_>,
    line_toks: &[Token],
) -> Result<Vec<Stmt>, Vec<Diagnostic>>
{
    let mut groups = split_top_level(line_toks, ";");
    if groups.len() == 1 { return parse_simple_stmt(parser, groups[0]).map(|s| vec![s]); }
    if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
    let mut out = Vec::with_capacity(groups.len());
    for (idx, grp) in groups.into_iter().enumerate()
    {
        if grp.is_empty()
        {
            let sp = line_toks[0].span;
            return Err(vec![Diagnostic::error(parser.filename, sp.line, sp.col, "TY001", "Empty statement before ';'")]);
        }
        if idx > 0 && matches!(grp[0].lexeme.as_str(), "if" | "elif" | "else" | "while" | "for" | "try" | "except" | "finally" | "with" | "def" | "class" | "async" | "interface")
        {
            let sp = grp[0].span;
            return Err(vec![Diagnostic::error(parser.filename, sp.line, sp.col, "TY001", format!("Compound statement '{}' not allowed after ';'", grp[0].lexeme))]);
        }
        out.push(parse_simple_stmt(parser, grp)?);
    }
    Ok(out)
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

    if kw == "yield"
    {
        let msg = if toks.get(1).is_some_and(|t| t.is_ident("from")) { "'yield from' is not supported yet" }
        else { "'yield' is not supported yet" };
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", msg)]);
    }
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
    if kw == "raise" { return parse_raise(toks, filename, span, &mut parser.next_id); }
    if kw == "assert" { return parse_assert(toks, filename, span, &mut parser.next_id); }
    if kw == "del" { return parse_del(toks, filename, span, &mut parser.next_id); }
    if matches!(kw, "global" | "nonlocal") { return parse_scope_names(kw, toks, filename, span, &mut parser.next_id); }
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
        return parse_assign_or_chain(toks, assign_idx, filename, span, &mut parser.next_id);
    }
    if toks.len() >= 2 && toks[0].is_valid_ident() && toks[1].is_op(":=")
    {
        return Err(vec![Diagnostic::error(filename, toks[1].span.line, toks[1].span.col, "TY001", "Assignment expression requires parentheses at statement level")]);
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
