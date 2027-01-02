//! Function parameter and function definition parsers.

use crate::diagnostics::Diagnostic;
use crate::syntax::_vis_decl::{parse_opt_type_params, split_header_and_suite};
use crate::syntax::ast::{Expr, NodeId, ParamKind, ParamNode, Stmt, StmtKind};
use crate::syntax::expr_parser::parse_expr;
use crate::syntax::stmt_parser::Parser;
use crate::syntax::token::{find_matching_bracket, find_top_level_op, split_top_level, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

fn param_err(filename: &str, span: Span, msg: impl Into<String>) -> Vec<Diagnostic>
{
    vec![Diagnostic::error(filename, span.line, span.col, "TY001", msg)]
}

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
    let mut params: Vec<ParamNode> = Vec::new();
    let mut seen_pos_only = false;
    let mut seen_star = false;
    let mut bare_star_span: Option<Span> = None;
    let mut seen_kwargs = false;
    let mut seen_pos_default = false;

    for grp in groups
    {
        if grp.is_empty() { return Err(param_err(filename, tokens[0].span, "Empty parameter")); }
        let p_span = grp[0].span;
        if seen_kwargs { return Err(param_err(filename, p_span, "Parameters cannot follow '**kwargs'")); }
        if grp.len() == 1 && grp[0].is_op("/")
        {
            if seen_pos_only { return Err(param_err(filename, p_span, "Duplicate '/' in parameter list")); }
            if seen_star { return Err(param_err(filename, p_span, "'/' cannot follow '*' in parameter list")); }
            if params.is_empty() { return Err(param_err(filename, p_span, "At least one parameter must precede '/'")); }
            for p in &mut params { p.kind = ParamKind::PosOnly; }
            seen_pos_only = true;
            continue;
        }
        if grp.len() == 1 && grp[0].is_op("*")
        {
            if seen_star { return Err(param_err(filename, p_span, "Duplicate '*' in parameter list")); }
            seen_star = true;
            bare_star_span = Some(p_span);
            continue;
        }
        let (kind, pos) = if grp[0].is_op("**")
        {
            seen_kwargs = true;
            (ParamKind::KwArgs, 1)
        }
        else if grp[0].is_op("*")
        {
            if seen_star { return Err(param_err(filename, p_span, "Duplicate '*' in parameter list")); }
            seen_star = true;
            (ParamKind::VarArgs, 1)
        }
        else if seen_star
        {
            bare_star_span = None;
            (ParamKind::KwOnly, 0)
        }
        else { (ParamKind::PosOrKw, 0) };

        let param = parse_single_param(grp, pos, kind, p_span, filename, next_id)?;
        if kind == ParamKind::PosOrKw
        {
            if param.default.is_some() { seen_pos_default = true; }
            else if seen_pos_default
            {
                return Err(param_err(filename, p_span, "Non-default parameter follows default parameter"));
            }
        }
        params.push(param);
    }
    if let Some(sp) = bare_star_span
    {
        return Err(param_err(filename, sp, "Named keyword-only parameters must follow bare '*'"));
    }
    Ok(params)
}

fn parse_single_param(
    grp: &[Token],
    pos: usize,
    kind: ParamKind,
    p_span: Span,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<ParamNode, Vec<Diagnostic>>
{
    if pos >= grp.len() || !grp[pos].is_valid_ident()
    {
        return Err(param_err(filename, p_span, "Expected parameter name"));
    }
    let name = grp[pos].lexeme.clone();
    let rest = &grp[pos + 1..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let before_eq = eq_idx.map_or(rest, |i| &rest[..i]);
    let col_idx = find_top_level_op(before_eq, &[":"], 0);
    if col_idx.is_some_and(|i| i != 0) || (col_idx.is_none() && !before_eq.is_empty())
    {
        return Err(param_err(filename, p_span, format!("Invalid parameter syntax near '{name}'")));
    }
    let type_ann = if col_idx.is_some()
    {
        if before_eq.len() < 2
        {
            return Err(param_err(filename, p_span, format!("Missing type annotation for '{name}'")));
        }
        Some(parse_type_tokens(&before_eq[1..], filename, next_id)?)
    }
    else { None };
    let default = if let Some(eq_i) = eq_idx
    {
        if matches!(kind, ParamKind::VarArgs | ParamKind::KwArgs)
        {
            return Err(param_err(filename, p_span, format!("Variadic parameter '{name}' cannot have a default value")));
        }
        if eq_i + 1 >= rest.len()
        {
            return Err(param_err(filename, p_span, format!("Missing default value for '{name}'")));
        }
        Some(parse_expr(&rest[eq_i + 1..], filename, next_id)?)
    }
    else { None };
    let id = *next_id;
    *next_id += 1;
    Ok(ParamNode { id, name, kind, type_ann, default, span: p_span.to(grp[grp.len() - 1].span) })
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
        return Err(param_err(filename, span, "Expected function name"));
    }
    let name = header[1].lexeme.clone();
    let (type_params, type_param_specs, idx) = parse_opt_type_params(header, 2, filename, &mut parser.next_id)?;
    if idx >= header.len() || !header[idx].is_op("(")
    {
        return Err(param_err(filename, span, "Expected '(' in function definition"));
    }
    let Some(close_p) = find_matching_bracket(header, idx) else
    {
        return Err(param_err(filename, span, "Unclosed '(' in function parameters"));
    };
    let params = parse_params(&header[idx + 1..close_p], filename, &mut parser.next_id)?;
    let ret_idx = close_p + 1;
    let ret = if ret_idx < header.len()
    {
        if !header[ret_idx].is_op("->") || ret_idx + 1 >= header.len()
        {
            return Err(param_err(filename, header[ret_idx].span, "Invalid return syntax"));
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
            type_param_specs,
            params,
            ret,
            body,
            decorators,
            is_async,
            is_private: false,
        },
    })
}
