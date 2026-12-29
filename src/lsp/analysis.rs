//! Document analysis, diagnostic conversion, hover, and completion for Tython LSP.

use std::collections::HashSet;

use crate::analysis::checker::{check_source, CheckResult};
use crate::analysis::scope::SymbolKind;
use crate::diagnostics::{Diagnostic, Severity};
use crate::lsp::hover::{decl_label, format_func, format_symbol, innermost_expr};
use crate::lsp::json::JsonValue;
use crate::lsp::protocol::uri_to_path;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::typesys::TType;

const BUILTIN_TYPES: &[&str] = &["int", "float", "str", "bool", "bytes", "None", "unknown", "never"];
const KEYWORDS: &[&str] = &[
    "const", "let", "interface", "type", "private", "public",
    "match", "case", "def", "class", "if", "elif", "else", "return",
];

fn symbol_kind_code(kind: SymbolKind) -> i64
{
    match kind
    {
        SymbolKind::Func => 3,
        SymbolKind::Let | SymbolKind::Param => 6,
        SymbolKind::Class | SymbolKind::TypeAlias => 7,
        SymbolKind::Interface => 8,
        SymbolKind::Import => 9,
        SymbolKind::Const => 21,
    }
}

/// Convert a 1-based Tython `Diagnostic` into an LSP `Diagnostic` JSON object.
pub fn diagnostic_to_lsp(diag: &Diagnostic) -> JsonValue
{
    let line_0 = diag.line.saturating_sub(1) as i64;
    let col_0 = diag.col.saturating_sub(1) as i64;
    let sev = if diag.severity == Severity::Error { 1 } else { 2 };
    let start = JsonValue::obj(vec![("line", JsonValue::Int(line_0)), ("character", JsonValue::Int(col_0))]);
    let end_col_0 = if diag.end_line == diag.line && diag.end_col > diag.col { diag.end_col.saturating_sub(1) as i64 } else { col_0 + 1 };
    let end = JsonValue::obj(vec![("line", JsonValue::Int(line_0)), ("character", JsonValue::Int(end_col_0))]);
    JsonValue::obj(vec![
        ("range", JsonValue::obj(vec![("start", start), ("end", end)])),
        ("severity", JsonValue::Int(sev)),
        ("code", JsonValue::Str(diag.code.clone())),
        ("source", JsonValue::Str("tython".to_string())),
        ("message", JsonValue::Str(diag.message.clone())),
    ])
}

/// Type-check document `text` for `uri` and return `(CheckResult, LSP diagnostics)`.
pub fn analyze_document(uri: &str, text: &str) -> (CheckResult, Vec<JsonValue>)
{
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let result = check_source(clean, &uri_to_path(uri));
    let lsp_diags = result.diagnostics.iter().map(diagnostic_to_lsp).collect();
    (result, lsp_diags)
}

fn word_at(text: &str, line: usize, character: usize) -> String
{
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let Some(src) = clean.split('\n').nth(line) else { return String::new(); };
    let chars: Vec<char> = src.strip_suffix('\r').unwrap_or(src).chars().collect();
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    if character >= chars.len() || !is_ident(chars[character]) { return String::new(); }
    let mut start = character;
    while start > 0 && is_ident(chars[start - 1]) { start -= 1; }
    let mut end = character + 1;
    while end < chars.len() && is_ident(chars[end]) { end += 1; }
    chars[start..end].iter().collect()
}

fn expr_label(result: &CheckResult, expr: &Expr) -> String
{
    let expr_t = &result.expr_types[&expr.id];
    if let ExprKind::Name(id) = &expr.kind
    {
        if let Some(sym) = result.symbols.get(id)
        {
            if sym.kind == SymbolKind::Func
            {
                if let TType::Func(fn_t) = &sym.ty { return format_func(id, fn_t); }
            }
            let prefix = match sym.kind
            {
                SymbolKind::Const => Some("const"),
                SymbolKind::Let => Some("let"),
                SymbolKind::Param => Some("param"),
                _ => None,
            };
            if let Some(p) = prefix { return format!("({p}) {id}: {}", format_type(expr_t)); }
        }
        return format!("{id}: {}", format_type(expr_t));
    }
    format_type(expr_t)
}

/// Compute an LSP `Hover` payload at 0-based `(line, character)`, or `None`.
pub fn hover_at(result: &CheckResult, text: &str, line: usize, character: usize) -> Option<JsonValue>
{
    let lineno = line + 1;
    let word = word_at(text, line, character);
    let mut label = decl_label(result, &word, lineno);
    if label.is_none()
    {
        if let Some(expr) = innermost_expr(result, &result.module, lineno, character + 1)
        {
            label = Some(expr_label(result, expr));
        }
    }
    if label.is_none() && !word.is_empty()
    {
        if let Some(sym) = result.symbols.get(&word) { label = Some(format_symbol(sym)); }
        else if let Some(tv) = result.type_env.get(&word)
        {
            label = Some(format!("type {word} = {}", format_type(tv)));
        }
    }
    let text_lbl = label?;
    let contents = JsonValue::obj(vec![
        ("kind", JsonValue::Str("markdown".into())),
        ("value", JsonValue::Str(format!("```tython\n{text_lbl}\n```"))),
    ]);
    Some(JsonValue::obj(vec![("contents", contents)]))
}

fn comp_item(label: &str, kind: i64, detail: String) -> JsonValue
{
    JsonValue::obj(vec![
        ("label", JsonValue::Str(label.to_string())),
        ("kind", JsonValue::Int(kind)),
        ("detail", JsonValue::Str(detail)),
    ])
}

/// Build LSP `CompletionItem` values from symbols, `type_env`, built-ins, and keywords.
pub fn completions_for(result: Option<&CheckResult>) -> Vec<JsonValue>
{
    let mut items = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if let Some(res) = result
    {
        for (name, sym) in &res.symbols
        {
            seen.insert(name.clone());
            items.push(comp_item(name, symbol_kind_code(sym.kind), format_type(&sym.ty)));
        }
        for (name, ty) in &res.type_env
        {
            if seen.insert(name.clone())
            {
                let kind = match ty { TType::Interface(_) => 8, TType::Class(_) => 7, _ => 25 };
                items.push(comp_item(name, kind, format_type(ty)));
            }
        }
    }
    for &tname in BUILTIN_TYPES
    {
        if seen.insert(tname.to_string()) { items.push(comp_item(tname, 7, "builtin type".into())); }
    }
    for &kw in KEYWORDS
    {
        if seen.insert(kw.to_string()) { items.push(comp_item(kw, 14, "keyword".into())); }
    }
    items
}
