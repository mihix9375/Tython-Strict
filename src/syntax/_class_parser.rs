//! Parser for Tython `class` declarations and class bodies.

use crate::diagnostics::Diagnostic;
use crate::syntax::_decl_parser::parse_interface_field;
use crate::syntax::_vis_decl::{parse_opt_type_params, split_header_and_suite, split_visibility};
use crate::syntax::ast::{Expr, InterfaceField, Stmt, StmtKind};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_matching_bracket, split_top_level, Span, Token};

/// Parse `class Name[T](Bases):` into a `StmtKind::ClassDef`.
pub(super) fn parse_class_def(
    parser: &mut Parser<'_>,
    line_tokens: &[Token],
    decorators: Vec<Expr>,
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let (name, type_params, type_param_specs, bases, keywords, inline) = parse_class_header(parser, line_tokens, span)?;
    let (fields, methods, body) = parse_class_body(parser, &inline, span)?;
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::ClassDef { name, type_params, type_param_specs, bases, keywords, fields, methods, body, decorators, is_private: false } })
}

type ClassHeader = (String, Vec<String>, Vec<crate::syntax::TypeParamSpec>, Vec<Expr>, Vec<(Option<String>, Expr)>, Vec<Token>);

fn parse_class_header(
    parser: &mut Parser<'_>,
    line_tokens: &[Token],
    span: Span,
) -> Result<ClassHeader, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (header, inline) = split_header_and_suite(line_tokens, filename)?;
    if header.len() < 2 || !header[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected class name")]);
    }
    let name = header[1].lexeme.clone();
    let (type_params, type_param_specs, mut idx) = parse_opt_type_params(header, 2, filename, &mut parser.next_id)?;
    let (mut bases, mut keywords) = (Vec::new(), Vec::new());
    if idx < header.len() && header[idx].is_op("(")
    {
        let Some(close_p) = find_matching_bracket(header, idx) else
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Unclosed '(' in class bases")]);
        };
        let mut groups = split_top_level(&header[idx + 1..close_p], ",");
        if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
        for grp in groups
        {
            if grp.is_empty() { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Empty base class expression")]); }
            if grp.len() >= 3 && grp[0].is_valid_ident() && grp[1].is_op("=")
            {
                keywords.push((Some(grp[0].lexeme.clone()), parse_expr(&grp[2..], filename, &mut parser.next_id)?));
            }
            else if grp.len() >= 2 && grp[0].is_op("**")
            {
                keywords.push((None, parse_expr(&grp[1..], filename, &mut parser.next_id)?));
            }
            else { bases.push(parse_expr(grp, filename, &mut parser.next_id)?); }
        }
        idx = close_p + 1;
    }
    if idx != header.len()
    {
        let t = &header[idx];
        return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Unexpected token in class header")]);
    }
    Ok((name, type_params, type_param_specs, bases, keywords, inline.to_vec()))
}

fn parse_class_body(
    parser: &mut Parser<'_>,
    inline: &[Token],
    span: Span,
) -> Result<(Vec<InterfaceField>, Vec<Stmt>, Vec<Stmt>), Vec<Diagnostic>>
{
    if !inline.is_empty() { return parse_class_inline(parser, inline); }
    parser.enter_depth(span)?;
    if let Err(e) = parser.expect_indent() { parser.exit_depth(); return Err(e); }
    let mut fields = Vec::new();
    let mut methods = Vec::new();
    let mut body = Vec::new();
    while !parser.consume_dedent()
    {
        let res = parse_class_member(parser, &mut fields, &mut methods, &mut body);
        if let Err(e) = res { parser.exit_depth(); return Err(e); }
    }
    parser.exit_depth();
    Ok((fields, methods, body))
}

fn parse_class_inline(
    parser: &mut Parser<'_>,
    inline: &[Token],
) -> Result<(Vec<InterfaceField>, Vec<Stmt>, Vec<Stmt>), Vec<Diagnostic>>
{
    let mut fields = Vec::new();
    let body = parser.parse_suite(inline)?;
    for stmt in &body
    {
        if let StmtKind::VarDecl { name, type_ann: Some(ty), is_private, .. } = &stmt.kind
        {
            let fid = parser.alloc();
            fields.push(InterfaceField { id: fid, name: name.clone(), type_ann: ty.clone(), optional: false, is_private: *is_private, span: stmt.span });
        }
    }
    Ok((fields, Vec::new(), body))
}

fn parse_class_member(
    parser: &mut Parser<'_>,
    fields: &mut Vec<InterfaceField>,
    methods: &mut Vec<Stmt>,
    body: &mut Vec<Stmt>,
) -> Result<(), Vec<Diagnostic>>
{
    let toks = parser.peek_line()?.to_vec();
    let (vis, rest) = split_visibility(&toks);
    if rest.len() >= 3 && rest[0].is_valid_ident() && rest[1].is_op("?")
    {
        parser.read_logical_line()?;
        fields.push(parse_interface_field(rest, parser.filename, vis == Some("private"), &mut parser.next_id)?);
        return Ok(());
    }
    for stmt in parser.parse_stmts()?
    {
        match &stmt.kind
        {
            StmtKind::FuncDef { .. } => methods.push(stmt.clone()),
            StmtKind::VarDecl { name, type_ann: Some(ty), is_private, .. } =>
            {
                let fid = parser.alloc();
                fields.push(InterfaceField { id: fid, name: name.clone(), type_ann: ty.clone(), optional: false, is_private: *is_private, span: stmt.span });
            }
            _ => {}
        }
        body.push(stmt);
    }
    Ok(())
}
