//! Parsers for `import ...` and `from ... import ...` statements.

use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{NodeId, Stmt, StmtKind};
use crate::syntax::token::{split_top_level, Span, Token};

/// Parse `import ...` or `from ... import ...` into `StmtKind::Import` / `ImportFrom`.
pub(super) fn parse_import(
    toks: &[Token],
    filename: &str,
    span: Span,
    next_id: &mut NodeId,
) -> Result<Stmt, Vec<Diagnostic>>
{
    if toks[0].lexeme == "import"
    {
        let names = parse_alias_list(&toks[1..], filename, true)?;
        let id = *next_id;
        *next_id += 1;
        return Ok(Stmt { id, span, kind: StmtKind::Import { names } });
    }
    let mut i = 1usize;
    let mut level = 0usize;
    while i < toks.len()
    {
        if toks[i].is_op(".") { level += 1; i += 1; }
        else if toks[i].is_op("...") { level += 3; i += 1; }
        else { break; }
    }
    let Some(imp_pos) = toks[i..].iter().position(|t| t.is_ident("import")) else
    {
        return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected 'import' in from-import")]);
    };
    let mod_toks = &toks[i..i + imp_pos];
    let module = if mod_toks.is_empty()
    {
        if level == 0 { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Expected module name")]); }
        String::new()
    }
    else { parse_dotted_name(mod_toks, filename, span)? };
    let mut rhs = &toks[i + imp_pos + 1..];
    if rhs.len() >= 2 && rhs[0].is_op("(") && rhs[rhs.len() - 1].is_op(")")
    {
        rhs = &rhs[1..rhs.len() - 1];
    }
    let names = if rhs.len() == 1 && rhs[0].is_op("*")
    {
        vec![("*".to_string(), None)]
    }
    else { parse_alias_list(rhs, filename, false)? };
    let id = *next_id;
    *next_id += 1;
    Ok(Stmt { id, span, kind: StmtKind::ImportFrom { module, names, level } })
}

fn parse_dotted_name(toks: &[Token], filename: &str, span: Span) -> Result<String, Vec<Diagnostic>>
{
    let mut parts = Vec::new();
    let mut expect_ident = true;
    for t in toks
    {
        if expect_ident
        {
            if !t.is_valid_ident() { return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Invalid module name")]); }
            parts.push(t.lexeme.as_str());
        }
        else if !t.is_op(".") { return Err(vec![Diagnostic::error(filename, t.span.line, t.span.col, "TY001", "Expected '.' in module path")]); }
        expect_ident = !expect_ident;
    }
    if expect_ident { return Err(vec![Diagnostic::error(filename, span.line, span.col, "TY001", "Trailing '.' in module path")]); }
    Ok(parts.join("."))
}

fn parse_alias_list(
    toks: &[Token],
    filename: &str,
    allow_dots: bool,
) -> Result<Vec<(String, Option<String>)>, Vec<Diagnostic>>
{
    if toks.is_empty() { return Err(vec![Diagnostic::error(filename, 1, 1, "TY001", "Empty import list")]); }
    let mut groups = split_top_level(toks, ",");
    if groups.last().is_some_and(|g| g.is_empty()) { groups.pop(); }
    let mut out = Vec::new();
    for g in groups
    {
        if g.is_empty() { return Err(vec![Diagnostic::error(filename, toks[0].span.line, toks[0].span.col, "TY001", "Invalid import syntax")]); }
        let (name_toks, alias) = if let Some(as_i) = g.iter().position(|t| t.is_ident("as"))
        {
            if as_i == 0 || as_i + 2 != g.len() || !g[as_i + 1].is_valid_ident()
            {
                return Err(vec![Diagnostic::error(filename, g[0].span.line, g[0].span.col, "TY001", "Invalid 'as' alias in import")]);
            }
            (&g[..as_i], Some(g[as_i + 1].lexeme.clone()))
        }
        else { (g, None) };
        let name = if allow_dots { parse_dotted_name(name_toks, filename, g[0].span)? }
        else if name_toks.len() == 1 && name_toks[0].is_valid_ident() { name_toks[0].lexeme.clone() }
        else { return Err(vec![Diagnostic::error(filename, g[0].span.line, g[0].span.col, "TY001", "Invalid imported name")]); };
        out.push((name, alias));
    }
    Ok(out)
}
