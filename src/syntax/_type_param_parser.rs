//! PEP 695 / PEP 696 generic type parameter parser (`[T: B, U: (A, B), V = int, **P, *Ts]`).

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{NodeId, TypeNode};
use crate::syntax::token::{find_matching_bracket, find_top_level_op, split_top_level, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

/// Parsed generic type parameter specification (bounds, constraints, defaults, `**P`, `*Ts`).
#[derive(Debug, Clone, PartialEq)]
pub struct TypeParamSpec
{
    pub name: String,
    pub bound: Option<TypeNode>,
    pub constraints: Vec<TypeNode>,
    pub default: Option<TypeNode>,
    pub is_param_spec: bool,
    pub is_var_tuple: bool,
    pub span: Span,
}

/// Parse optional `[...]` type parameter list starting at `header[idx]`, returning `(names, specs, next_idx)`.
pub(super) fn parse_opt_type_param_specs(
    header: &[Token],
    idx: usize,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<(Vec<String>, Vec<TypeParamSpec>, usize), Vec<Diagnostic>>
{
    if idx >= header.len() || !header[idx].is_op("[")
    {
        return Ok((Vec::new(), Vec::new(), idx));
    }
    let Some(close_idx) = find_matching_bracket(header, idx) else
    {
        let t = &header[idx];
        return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Unclosed '['")]);
    };
    let inner = &header[idx + 1..close_idx];
    if inner.is_empty()
    {
        let t = &header[idx];
        return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Empty generic type parameter list")]);
    }
    let mut parts = split_top_level(inner, ",");
    if parts.last().is_some_and(|p| p.is_empty()) { parts.pop(); }
    let (mut names, mut specs, mut seen_default) = (Vec::new(), Vec::new(), false);
    for part in parts
    {
        let spec = parse_single_tp(part, inner[0].span, filename, next_id)?;
        if spec.default.is_some() { seen_default = true; }
        else if seen_default
        {
            return Err(vec![Diagnostic::error(filename, spec.span.line, spec.span.col, "TY001", "Type parameter without default cannot follow one with default")]);
        }
        names.push(spec.name.clone());
        specs.push(spec);
    }
    if names.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, inner[0].span.line, inner[0].span.col, "TY001", "Empty type parameters")]);
    }
    Ok((names, specs, close_idx + 1))
}

fn parse_single_tp(
    part: &[Token],
    fallback_span: Span,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<TypeParamSpec, Vec<Diagnostic>>
{
    let Some(first) = part.first() else
    {
        return Err(vec![Diagnostic::error(filename, fallback_span.line, fallback_span.col, "TY001", "Invalid type parameter name")]);
    };
    let (is_param_spec, is_var_tuple, pos) = if first.is_op("**") { (true, false, 1) }
    else if first.is_op("*") { (false, true, 1) }
    else { (false, false, 0) };
    let Some(name_tok) = part.get(pos).filter(|t| t.is_valid_ident()) else
    {
        return Err(vec![Diagnostic::error(filename, first.span.line, first.span.col, "TY001", "Invalid type parameter name")]);
    };
    let name = name_tok.lexeme.clone();
    let rest = &part[pos + 1..];
    let eq_idx = find_top_level_op(rest, &["="], 0);
    let before_eq = eq_idx.map_or(rest, |i| &rest[..i]);
    let default = if let Some(ei) = eq_idx
    {
        let dtoks = &rest[ei + 1..];
        if dtoks.is_empty()
        {
            return Err(vec![Diagnostic::error(filename, rest[ei].span.line, rest[ei].span.col, "TY001", format!("Missing default type for '{name}'"))]);
        }
        Some(parse_type_tokens(dtoks, filename, next_id)?)
    }
    else { None };
    let (bound, constraints) = if before_eq.is_empty()
    {
        (None, Vec::new())
    }
    else if is_param_spec || is_var_tuple
    {
        return Err(vec![Diagnostic::error(filename, before_eq[0].span.line, before_eq[0].span.col, "TY001", format!("Type parameter '{name}' cannot have a bound"))]);
    }
    else if before_eq[0].is_op(":") && before_eq.len() >= 2
    {
        parse_bound_or_constraints(&before_eq[1..], filename, next_id)?
    }
    else
    {
        return Err(vec![Diagnostic::error(filename, before_eq[0].span.line, before_eq[0].span.col, "TY001", "Invalid type parameter name")]);
    };
    let span = first.span.to(part.last().map_or(first.span, |t| t.span));
    Ok(TypeParamSpec { name, bound, constraints, default, is_param_spec, is_var_tuple, span })
}

fn parse_bound_or_constraints(
    toks: &[Token],
    filename: &str,
    next_id: &mut NodeId,
) -> Result<(Option<TypeNode>, Vec<TypeNode>), Vec<Diagnostic>>
{
    if toks[0].is_op("(") && find_matching_bracket(toks, 0) == Some(toks.len() - 1)
    {
        let inner = &toks[1..toks.len() - 1];
        if find_top_level_op(inner, &[","], 0).is_some()
        {
            let mut items = split_top_level(inner, ",");
            if items.last().is_some_and(|g| g.is_empty()) { items.pop(); }
            if items.len() < 2
            {
                return Err(vec![Diagnostic::error(filename, toks[0].span.line, toks[0].span.col, "TY001", "Type parameter constraints require at least 2 types")]);
            }
            let mut out = Vec::with_capacity(items.len());
            for it in items
            {
                if it.is_empty() { return Err(vec![Diagnostic::error(filename, toks[0].span.line, toks[0].span.col, "TY001", "Empty constraint in type parameter")]); }
                out.push(parse_type_tokens(it, filename, next_id)?);
            }
            return Ok((None, out));
        }
    }
    Ok((Some(parse_type_tokens(toks, filename, next_id)?), Vec::new()))
}
