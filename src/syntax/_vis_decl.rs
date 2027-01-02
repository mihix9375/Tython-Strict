//! Soft visibility modifiers, header splitting, generic type parameters, and type aliases.

use crate::diagnostics::Diagnostic;
use crate::syntax::_type_param_parser::{parse_opt_type_param_specs, TypeParamSpec};
use crate::syntax::ast::{NodeId, Stmt, StmtKind};
use crate::syntax::token::{find_top_level_op, Span, Token};
use crate::syntax::type_parser::parse_type_tokens;

/// Return true if `tokens` begin a declaration that accepts `private` or `public`.
pub(super) fn is_declarable_start(tokens: &[Token]) -> bool
{
    if tokens.is_empty() { return false; }
    let first = tokens[0].lexeme.as_str();
    if matches!(first, "const" | "let" | "def" | "class") { return true; }
    if first == "async" && tokens.get(1).is_some_and(|t| t.lexeme == "def") { return true; }
    if first == "interface" && tokens.get(1).is_some_and(Token::is_valid_ident) { return true; }
    if first == "type"
        && tokens.len() >= 3
        && tokens[1].is_valid_ident()
        && matches!(tokens[2].lexeme.as_str(), "=" | "[")
    {
        return true;
    }
    if tokens.len() >= 3 && tokens[0].is_valid_ident()
    {
        if tokens[1].is_op(":") { return true; }
        if tokens.len() >= 4 && tokens[1].is_op("?") && tokens[2].is_op(":") { return true; }
    }
    false
}

/// Strip a leading `private` or `public` modifier when followed by a declarable construct.
pub(super) fn split_visibility(tokens: &[Token]) -> (Option<&str>, &[Token])
{
    if tokens.len() >= 2
        && matches!(tokens[0].lexeme.as_str(), "private" | "public")
        && is_declarable_start(&tokens[1..])
    {
        return (Some(tokens[0].lexeme.as_str()), &tokens[1..]);
    }
    (None, tokens)
}

/// Set `is_private` on a declarable statement node.
pub(super) fn with_private(mut stmt: Stmt, priv_flag: bool) -> Stmt
{
    if !priv_flag { return stmt; }
    match &mut stmt.kind
    {
        StmtKind::VarDecl { is_private, .. }
        | StmtKind::TypeAlias { is_private, .. }
        | StmtKind::FuncDef { is_private, .. }
        | StmtKind::ClassDef { is_private, .. }
        | StmtKind::InterfaceDef { is_private, .. } => *is_private = true,
        _ => {}
    }
    stmt
}

/// Split a compound statement line at its top-level `:` into header and inline suite.
pub(super) fn split_header_and_suite<'a>(
    line_tokens: &'a [Token],
    filename: &str,
) -> Result<(&'a [Token], &'a [Token]), Vec<Diagnostic>>
{
    let Some(colon_idx) = find_top_level_op(line_tokens, &[":"], 0) else
    {
        let last = &line_tokens[line_tokens.len() - 1];
        return Err(vec![Diagnostic::error(filename, last.span.line, last.span.col, "TY001", "Expected ':'")]);
    };
    Ok((&line_tokens[..colon_idx], &line_tokens[colon_idx + 1..]))
}

/// Parse optional `[T: B, U = int, **P]` generic type parameters starting at `header[idx]`.
pub(super) fn parse_opt_type_params(
    header: &[Token],
    idx: usize,
    filename: &str,
    next_id: &mut NodeId,
) -> Result<(Vec<String>, Vec<TypeParamSpec>, usize), Vec<Diagnostic>>
{
    parse_opt_type_param_specs(header, idx, filename, next_id)
}

/// Parse `type Name[T] = Type` into a `StmtKind::TypeAlias`.
pub(super) fn parse_type_alias(
    tokens: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    if tokens.len() < 4 || !tokens[1].is_valid_ident()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Invalid type alias declaration")]);
    }
    let name = tokens[1].lexeme.clone();
    let (type_params, type_param_specs, idx) = parse_opt_type_params(tokens, 2, filename, next_id)?;
    if idx >= tokens.len() || !tokens[idx].is_op("=")
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected '=' in type alias")]);
    }
    let rhs = &tokens[idx + 1..];
    if rhs.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected type expression after '='")]);
    }
    let value = parse_type_tokens(rhs, filename, next_id)?;
    let full_span = span.to(tokens[tokens.len() - 1].span);
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span: full_span, kind: StmtKind::TypeAlias { name, type_params, type_param_specs, value, is_private: false } })
}
