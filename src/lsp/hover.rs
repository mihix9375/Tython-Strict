//! Declaration header and innermost-expression hover helpers for Tython LSP.

use crate::analysis::checker::CheckResult;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::lsp::_hover_walk::WalkCtx;
use crate::syntax::ast::{Expr, ModuleNode, Stmt, StmtKind, VarKind};
use crate::types::format::format_type;
use crate::types::typesys::{FuncType, TType};

/// Format a `FuncType` signature with its function name.
pub fn format_func(name: &str, fn_t: &FuncType) -> String
{
    let pfx = if fn_t.is_async { "async def" } else { "def" };
    if fn_t.any_params { return format!("{pfx} {name}(...) -> {}", format_type(&fn_t.ret)); }
    let params: Vec<String> = fn_t.params.iter()
        .map(|p| format!("{}: {}", p.name, format_type(&p.ty)))
        .collect();
    format!("{pfx} {name}({}) -> {}", params.join(", "), format_type(&fn_t.ret))
}

/// Format a bound `Symbol` into a concise Tython hover label.
pub fn format_symbol(sym: &Symbol) -> String
{
    match sym.kind
    {
        SymbolKind::Func =>
        {
            if let TType::Func(fn_t) = &sym.ty { return format_func(&sym.name, fn_t); }
            format!("{}: {}", sym.name, format_type(&sym.ty))
        }
        SymbolKind::Const => format!("(const) {}: {}", sym.name, format_type(&sym.ty)),
        SymbolKind::Let => format!("(let) {}: {}", sym.name, format_type(&sym.ty)),
        SymbolKind::Param => format!("(param) {}: {}", sym.name, format_type(&sym.ty)),
        SymbolKind::TypeAlias => format!("type {} = {}", sym.name, format_type(&sym.ty)),
        SymbolKind::Class => format!("class {}", sym.name),
        SymbolKind::Interface => format!("interface {}", sym.name),
        SymbolKind::Import => format!("{}: {}", sym.name, format_type(&sym.ty)),
    }
}

/// Return hover label if `(word, lineno)` matches a declaration header in `result`.
pub fn decl_label(result: &CheckResult, word: &str, lineno: usize) -> Option<String>
{
    if word.is_empty() { return None; }
    find_decl_in_stmts(result, &result.module.body, word, lineno, None)
}

fn lookup_fn_type<'a>(result: &'a CheckResult, name: &str, cls: Option<&str>) -> Option<&'a FuncType>
{
    if let Some(c_name) = cls
    {
        if let Some(TType::Class(cls_t)) = result.type_env.get(c_name)
        {
            if let Some((_, ft)) = cls_t.methods.iter().find(|(mn, _)| mn == name) { return Some(ft); }
        }
    }
    match result.symbols.get(name)
    {
        Some(sym) => if let TType::Func(ft) = &sym.ty { Some(ft) } else { None },
        None => None,
    }
}

fn find_decl_in_stmts(
    result: &CheckResult,
    stmts: &[Stmt],
    word: &str,
    lineno: usize,
    in_class: Option<&str>,
) -> Option<String>
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::VarDecl { kind, name, .. } if stmt.span.line == lineno && name == word =>
            {
                if let Some(vt) = result.var_types.get(&stmt.id)
                {
                    let k = if *kind == VarKind::Const { "const" } else { "let" };
                    return Some(format!("({k}) {name}: {}", format_type(vt)));
                }
            }
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let fn_t = lookup_fn_type(result, name, in_class);
                if stmt.span.line == lineno && name == word
                {
                    if let Some(ft) = fn_t { return Some(format_func(name, ft)); }
                }
                for (idx, p) in params.iter().enumerate()
                {
                    if p.span.line == lineno && p.name == word
                    {
                        if let Some(pt) = fn_t.and_then(|ft| ft.params.get(idx))
                        {
                            return Some(format!("(param) {}: {}", p.name, format_type(&pt.ty)));
                        }
                    }
                }
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::ClassDef { name, body, .. } =>
            {
                if stmt.span.line == lineno && name == word
                {
                    if let Some(sym) = result.symbols.get(word) { return Some(format_symbol(sym)); }
                }
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, Some(name.as_str()))
                {
                    return Some(lbl);
                }
            }
            StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. }
                if stmt.span.line == lineno && name == word =>
            {
                if let Some(sym) = result.symbols.get(word) { return Some(format_symbol(sym)); }
            }
            StmtKind::If { body, orelse, .. } =>
            {
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
                if let Some(lbl) = find_decl_in_stmts(result, orelse, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::While { body, orelse, .. } =>
            {
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
                if let Some(lbl) = find_decl_in_stmts(result, orelse, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::With { body, .. } =>
            {
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::For { body, orelse, .. } =>
            {
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
                if let Some(lbl) = find_decl_in_stmts(result, orelse, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                if let Some(lbl) = find_decl_in_stmts(result, body, word, lineno, None) { return Some(lbl); }
                for h in handlers
                {
                    if let Some(lbl) = find_decl_in_stmts(result, &h.body, word, lineno, None) { return Some(lbl); }
                }
                if let Some(lbl) = find_decl_in_stmts(result, orelse, word, lineno, None) { return Some(lbl); }
                if let Some(lbl) = find_decl_in_stmts(result, finalbody, word, lineno, None) { return Some(lbl); }
            }
            StmtKind::Match { cases, .. } =>
            {
                for c in cases
                {
                    if let Some(lbl) = find_decl_in_stmts(result, &c.body, word, lineno, None) { return Some(lbl); }
                }
            }
            _ => {}
        }
    }
    None
}

/// Find the smallest typed `Expr` covering 1-based `(line, col)`.
pub fn innermost_expr<'a>(
    result: &CheckResult,
    module: &'a ModuleNode,
    line: usize,
    col: usize,
) -> Option<&'a Expr>
{
    let mut ctx = WalkCtx { res: result, line, col, best: None };
    for stmt in &module.body { ctx.stmt(stmt); }
    ctx.best.map(|(e, _)| e)
}
