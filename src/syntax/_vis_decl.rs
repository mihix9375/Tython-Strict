//! Soft visibility modifiers, header splitting, generic type parameters, and type aliases.

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{NodeId, Stmt, StmtKind};
use crate::syntax::token::{find_matching_bracket, find_top_level_op, split_top_level, Span, Token};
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

/// Parse optional `[T, U]` generic type parameters starting at `header[idx]`.
pub(super) fn parse_opt_type_params(
    header: &[Token],
    idx: usize,
    filename: &str,
) -> Result<(Vec<String>, usize), Vec<Diagnostic>>
{
    if idx < header.len() && header[idx].is_op("[")
    {
        let Some(close_idx) = find_matching_bracket(header, idx) else
        {
            let t = &header[idx];
            return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Unclosed '['")]);
        };
        let names = parse_type_params(&header[idx + 1..close_idx], filename)?;
        return Ok((names, close_idx + 1));
    }
    Ok((Vec::new(), idx))
}

fn parse_type_params(tokens: &[Token], filename: &str) -> Result<Vec<String>, Vec<Diagnostic>>
{
    if tokens.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Empty generic type parameter list")]);
    }
    let mut parts = split_top_level(tokens, ",");
    if parts.last().is_some_and(|p| p.is_empty()) { parts.pop(); }
    let mut names = Vec::new();
    for part in parts
    {
        if part.len() != 1 || !part[0].is_valid_ident()
        {
            let tok = part.first().unwrap_or(&tokens[0]);
            return Err(vec![Diagnostic::error(filename, tok.span.line, tok.span.col, "TY001", "Invalid type parameter name")]);
        }
        names.push(part[0].lexeme.clone());
    }
    if names.is_empty()
    {
        return Err(vec![Diagnostic::error(filename, tokens[0].span.line, tokens[0].span.col, "TY001", "Empty type parameters")]);
    }
    Ok(names)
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
    let (type_params, idx) = parse_opt_type_params(tokens, 2, filename)?;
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
    Ok(Stmt { id, span: full_span, kind: StmtKind::TypeAlias { name, type_params, value, is_private: false } })
}
