//! Parser for Tython `interface` declarations and shared field annotations.

use crate::diagnostics::Diagnostic;
use crate::syntax::_func_parser::parse_func_def;
use crate::syntax::_vis_decl::{parse_opt_type_params, split_header_and_suite, split_visibility};
use crate::syntax::ast::{ExprKind, InterfaceField, InterfaceMethod, NodeId, Stmt, StmtKind};
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

fn is_valid_interface_body(body: &[Stmt]) -> bool
{
    if body.is_empty() { return false; }
    for stmt in body
    {
        match &stmt.kind
        {
            StmtKind::Pass => {}
            StmtKind::ExprStmt(e) if matches!(e.kind, ExprKind::Ellipsis | ExprKind::Str(_)) => {}
            _ => return false,
        }
    }
    true
}

/// Parse `name[?]: Type` into an `InterfaceField`.
pub(super) fn parse_interface_field(
    toks: &[Token],
    filename: &str,
    is_private: bool,
    next_id: &mut NodeId,
) -> Result<InterfaceField, Vec<Diagnostic>>
{
    let start = toks[0].span;
    if !toks[0].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, start.line, start.col, "TY001", "Expected field name")]);
    }
    let optional = toks.get(1).is_some_and(|t| t.is_op("?"));
    let colon_pos = if optional { 2 } else { 1 };
    if toks.len() <= colon_pos + 1 || !toks[colon_pos].is_op(":")
    {
        return Err(vec![Diagnostic::error(filename, start.line, start.col, "TY001", "Expected ':' and type annotation for field")]);
    }
    let type_ann = parse_type_tokens(&toks[colon_pos + 1..], filename, next_id)?;
    let span = start.to(type_ann.span());
    let id = *next_id;
    *next_id += 1;
    Ok(InterfaceField { id, name: toks[0].lexeme.clone(), type_ann, optional, is_private, span })
}

/// Parse `interface Name[T]:` into a `StmtKind::InterfaceDef`.
pub(super) fn parse_interface(
    parser: &mut Parser<'_>,
    line_tokens: &[Token],
    span: Span,
) -> Result<Stmt, Vec<Diagnostic>>
{
    let filename = parser.filename;
    let (header, inline) = split_header_and_suite(line_tokens, filename)?;
    if header.len() < 2 || !header[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected interface name")]);
    }
    let name = header[1].lexeme.clone();
    let (type_params, type_param_specs, idx) = parse_opt_type_params(header, 2, filename, &mut parser.next_id)?;
    if idx != header.len()
    {
        let t = &header[idx];
        return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Unexpected token in header")]);
    }
    if !inline.is_empty()
    {
        if inline.len() != 1 || inline[0].lexeme != "pass"
        {
            return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Inline interface body only supports 'pass'")]);
        }
        let id = parser.alloc();
        return Ok(Stmt { id, span, kind: StmtKind::InterfaceDef { name, type_params, type_param_specs: type_param_specs.clone(), fields: vec![], methods: vec![], is_private: false } });
    }
    let mut fields = Vec::new();
    let mut methods = Vec::new();
    parser.enter_depth(span)?;
    let res = parse_interface_body(parser, &mut fields, &mut methods);
    parser.exit_depth();
    res?;
    let id = parser.alloc();
    Ok(Stmt { id, span, kind: StmtKind::InterfaceDef { name, type_params, type_param_specs, fields, methods, is_private: false } })
}

fn parse_interface_body(
    parser: &mut Parser<'_>,
    fields: &mut Vec<InterfaceField>,
    methods: &mut Vec<InterfaceMethod>,
) -> Result<(), Vec<Diagnostic>>
{
    let filename = parser.filename;
    parser.expect_indent()?;
    while !parser.consume_dedent()
    {
        let toks = parser.read_logical_line()?.to_vec();
        let (vis, rest) = split_visibility(&toks);
        if vis == Some("private")
        {
            return Err(vec![Diagnostic::error(filename, toks[0].span.line, toks[0].span.col, "TY001", "Interface members cannot be private")]);
        }
        if rest.len() == 1 && rest[0].lexeme == "pass" { continue; }
        if rest[0].lexeme == "def"
        {
            let mut fn_stmt = parse_func_def(parser, rest, vec![], false, rest[0].span)?;
            if let StmtKind::FuncDef { name: mname, params, ret, body, .. } = std::mem::replace(&mut fn_stmt.kind, StmtKind::Pass)
            {
                if !is_valid_interface_body(&body)
                {
                    return Err(vec![Diagnostic::error(filename, fn_stmt.span.line, fn_stmt.span.col, "TY001", "Interface methods must use '...' or 'pass'")]);
                }
                let mid = parser.alloc();
                methods.push(InterfaceMethod { id: mid, name: mname, params, ret, is_private: false, span: fn_stmt.span });
            }
        }
        else { fields.push(parse_interface_field(rest, filename, false, &mut parser.next_id)?); }
    }
    Ok(())
}
