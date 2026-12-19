//! Import binding and dotted `ModuleType` resolution helpers (`#166`, `#175`).

use std::collections::BTreeSet;

use crate::analysis::_import_probe::{is_self_init_target, merge_module_types, resolve_module_type_impl, warn_if_missing_module, wrap_dotted_module};
use crate::analysis::module_loader::{ModuleExports, ModuleLoader};
use crate::analysis::scope::{ScopeId, ScopeTable, Symbol, SymbolKind};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Stmt, StmtKind, TypeNode};
use crate::syntax::token::Span;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::TType;

fn merge_diags(diagnostics: &mut Vec<Diagnostic>, extra: &[Diagnostic]) { for d in extra { if !diagnostics.contains(d) { diagnostics.push(d.clone()); } } }

fn define_import(
    scopes: &mut ScopeTable, scope: ScopeId, type_env: &mut TypeEnv, name: String, ty: TType,
    line: usize, col: usize, diagnostics: &mut Vec<Diagnostic>, filename: &str,
)
{
    if let Some(ex) = scopes.lookup_local(scope, &name).cloned()
    {
        if ex.kind == SymbolKind::Import
        {
            let merged = match (&ex.ty, &ty)
            {
                (TType::Module(m1), TType::Module(m2)) if m1.name == m2.name => Some(TType::Module(merge_module_types(m1, m2))),
                (TType::Unknown, TType::Module(_)) => Some(ty.clone()),
                (TType::Module(_), TType::Unknown) | (TType::Unknown, TType::Unknown) => Some(ex.ty.clone()),
                _ => None,
            };
            if let Some(mt) = merged
            {
                if matches!(mt, TType::Module(_)) { type_env.insert(name.clone(), mt.clone()); }
                scopes.redefine(scope, Symbol::new(name, mt, SymbolKind::Import, ex.line, ex.col, false));
                return;
            }
        }
    }
    if !scopes.define(scope, Symbol::new(name.clone(), ty, SymbolKind::Import, line, col, false)) { diagnostics.push(Diagnostic::error(filename, line, col, "TY101", format!("Duplicate name '{name}'"))); }
}

/// Bind `Import` or `ImportFrom` statement names using `loader`.
pub fn bind_import_stmt(
    stmt: &Stmt, scopes: &mut ScopeTable, scope: ScopeId, type_env: &mut TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, loader: &mut ModuleLoader,
)
{
    let (line, col) = (stmt.span.line, stmt.span.col);
    match &stmt.kind
    {
        StmtKind::Import { names } =>
        {
            for (name, alias) in names
            {
                if name == "*" { continue; }
                let bound = alias.clone().unwrap_or_else(|| name.split('.').next().unwrap_or(name).to_string());
                let target_mod = if alias.is_some() || !name.contains('.') { name.as_str() } else { bound.as_str() };
                let exports = loader.resolve(target_mod, 0, Some(filename), diagnostics, line, col);
                let sym_t = if let Some(exp) = exports
                {
                    merge_diags(diagnostics, &exp.diagnostics);
                    let mut mt = exp.to_module_type();
                    if name.contains('.') && alias.is_none()
                    {
                        if let Some(sub) = loader.resolve(name, 0, Some(filename), diagnostics, line, col)
                        {
                            merge_diags(diagnostics, &sub.diagnostics);
                            mt = merge_module_types(&mt, &wrap_dotted_module(&bound, name, sub.to_module_type()));
                        }
                        else { warn_if_missing_module(name, filename, &loader.search_paths, line, col, diagnostics); }
                    }
                    let mod_t = TType::Module(mt);
                    type_env.insert(bound.clone(), mod_t.clone());
                    mod_t
                }
                else if name.contains('.') && alias.is_none()
                {
                    if let Some(sub) = loader.resolve(name, 0, Some(filename), diagnostics, line, col)
                    {
                        merge_diags(diagnostics, &sub.diagnostics);
                        let mod_t = TType::Module(wrap_dotted_module(&bound, name, sub.to_module_type()));
                        type_env.insert(bound.clone(), mod_t.clone());
                        mod_t
                    }
                    else { warn_if_missing_module(name, filename, &loader.search_paths, line, col, diagnostics); TType::Unknown }
                }
                else { warn_if_missing_module(target_mod, filename, &loader.search_paths, line, col, diagnostics); TType::Unknown };
                define_import(scopes, scope, type_env, bound, sym_t, line, col, diagnostics, filename);
            }
        }
        StmtKind::ImportFrom { module, names, level } =>
        {
            if *level > 0 && loader.pkg_depth.is_some_and(|d| *level > d)
            {
                diagnostics.push(Diagnostic::error(filename, line, col, "TY104", format!("Relative import beyond top-level package ('{}{module}')", ".".repeat(*level))));
            }
            let before = diagnostics.len();
            if !is_self_init_target(loader, module, *level, filename)
            {
                if let Some(exp) = loader.resolve(module, *level, Some(filename), diagnostics, line, col)
                {
                    bind_from_exports(&exp, module, *level, names, line, col, scopes, scope, type_env, diagnostics, filename, loader);
                    return;
                }
            }
            let emitted_cycle = diagnostics[before..].iter().any(|d| d.code == "TY103");
            if *level > 0 && !module.is_empty() && !emitted_cycle
            {
                diagnostics.push(Diagnostic::error(filename, line, col, "TY104", format!("Cannot resolve relative module '{}{module}'", ".".repeat(*level))));
            }
            else if *level == 0 && !module.is_empty() && !emitted_cycle
            {
                warn_if_missing_module(module, filename, &loader.search_paths, line, col, diagnostics);
            }
            for (name, alias) in names
            {
                if name == "*" { continue; }
                let bound = alias.clone().unwrap_or_else(|| name.split('.').next().unwrap_or(name).to_string());
                let mut sym_t = TType::Unknown;
                if module.is_empty() && *level > 0
                {
                    let sub_before = diagnostics.len();
                    if let Some(sub) = loader.resolve(name, *level, Some(filename), diagnostics, line, col)
                    {
                        merge_diags(diagnostics, &sub.diagnostics);
                        let mod_t = TType::Module(sub.to_module_type());
                        type_env.insert(bound.clone(), mod_t.clone());
                        sym_t = mod_t;
                    }
                    else if !emitted_cycle && !diagnostics[sub_before..].iter().any(|d| d.code == "TY103")
                    {
                        diagnostics.push(Diagnostic::error(filename, line, col, "TY104", format!("Cannot resolve relative module '{}{name}'", ".".repeat(*level))));
                    }
                }
                define_import(scopes, scope, type_env, bound, sym_t, line, col, diagnostics, filename);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn bind_from_exports(
    exp: &ModuleExports, module: &str, level: usize, names: &[(String, Option<String>)],
    line: usize, col: usize, scopes: &mut ScopeTable, scope: ScopeId,
    type_env: &mut TypeEnv, diagnostics: &mut Vec<Diagnostic>, filename: &str, loader: &mut ModuleLoader,
)
{
    merge_diags(diagnostics, &exp.diagnostics);
    for (name, alias) in names
    {
        if name == "*"
        {
            for (sym_name, sym_obj) in &exp.symbols
            {
                if !exp.private_names.contains(sym_name)
                {
                    scopes.define(scope, Symbol::new(sym_name, sym_obj.ty.clone(), SymbolKind::Import, line, col, false));
                    if let Some(t) = exp.type_env.get(sym_name) { type_env.insert(sym_name.clone(), t.clone()); }
                }
            }
            continue;
        }
        let bound = alias.clone().unwrap_or_else(|| name.clone());
        let sym_t = if exp.private_names.contains(name)
        {
            diagnostics.push(Diagnostic::error(filename, line, col, "TY211", format!("Cannot import private symbol '{name}' from '{module}'")));
            TType::Unknown
        }
        else if !exp.symbols.contains_key(name) && !exp.type_env.contains_key(name)
        {
            let sub_mod = if module.is_empty() { name.clone() } else { format!("{module}.{name}") };
            if let Some(sub_exp) = loader.resolve(&sub_mod, level, Some(filename), diagnostics, line, col)
            {
                merge_diags(diagnostics, &sub_exp.diagnostics);
                let mod_t = TType::Module(sub_exp.to_module_type());
                type_env.insert(bound.clone(), mod_t.clone());
                mod_t
            }
            else { diagnostics.push(Diagnostic::error(filename, line, col, "TY104", format!("Module '{module}' has no exported member '{name}'"))); TType::Unknown }
        }
        else
        {
            if let Some(t) = exp.type_env.get(name) { type_env.insert(bound.clone(), t.clone()); }
            exp.symbols.get(name).map(|s| s.ty.clone()).unwrap_or_else(|| exp.type_env[name].clone())
        };
        define_import(scopes, scope, type_env, bound, sym_t, line, col, diagnostics, filename);
    }
}

/// Resolve `mod.TypeName` dotted type references against `ModuleType` in `type_env`.
pub fn resolve_module_type(
    name: &str, args: &[TypeNode], span: Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &BTreeSet<String>,
) -> Option<TType> { resolve_module_type_impl(name, args, span, type_env, diagnostics, filename, type_params) }
