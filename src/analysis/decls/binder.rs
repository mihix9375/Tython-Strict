//! Top-level declaration binder and symbol pre-registration for Tython modules.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::analysis::constraints::{infer_orderable_tps, propagate_orderable_tps};
use crate::analysis::decls::dataclass::DcAliases;
pub use crate::analysis::decls::decl_bind::{resolve_class as bind_resolve_class, resolve_func_type as bind_resolve_func_type, resolve_interface as bind_resolve_interface, resolve_params};
use crate::analysis::decls::decl_bind::{make_class_def_id, resolve_class_full, resolve_func_type_with_specs, resolve_interface};
use crate::analysis::decls::gen_check::body_has_yield;
use crate::analysis::decls::overload_bind::{attach_overload_or_finalize, is_overload_dec, report_missing_overload_impls};
use crate::analysis::module_loader::{real_file_path, CheckTypyFn, ModuleLoader};
use crate::analysis::modules::import_bind::bind_import_stmt;
pub use crate::analysis::modules::import_bind::{bind_import_stmt as bind_import, resolve_module_type};
use crate::analysis::modules::pyi::reexport::snapshot_init_partial_exports;
use crate::analysis::modules::untyped_probe::{contains_type_ref, has_unguarded_alias_cycle};
use crate::analysis::scope::{BindResult, ScopeTable, Symbol, SymbolKind};
use crate::analysis::stmt::ctrl_hoist::prebind_if_vars;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{ModuleNode, NodeId, Stmt, StmtKind};
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

/// Pre-register and resolve all top-level declarations in a `ModuleNode`.
pub fn bind_module(
    module: &ModuleNode, filename: &str, loader: &mut ModuleLoader, check_dep: Option<CheckTypyFn>,
) -> BindResult
{
    let self_path = real_file_path(Some(filename));
    let mut added_loading = false;
    if let Some(ref p) = self_path { if loader.loading.insert(p.clone()) { added_loading = true; } }
    let prev_check = loader.check_dep;
    if check_dep.is_some() { loader.check_dep = check_dep; }

    let res = bind_module_body(module, filename, loader, self_path.as_deref());

    loader.check_dep = prev_check;
    if added_loading { if let Some(ref p) = self_path { loader.loading.remove(p); loader.partial_exports.remove(p); } }
    res
}

fn decl_name(stmt: &Stmt) -> Option<(&str, bool, bool)>
{
    match &stmt.kind
    {
        StmtKind::TypeAlias { name, is_private, .. }
        | StmtKind::InterfaceDef { name, is_private, .. }
        | StmtKind::ClassDef { name, is_private, .. } => Some((name.as_str(), *is_private, false)),
        StmtKind::FuncDef { name, is_private, .. } => Some((name.as_str(), *is_private, true)),
        _ => None,
    }
}

fn bind_module_body(module: &ModuleNode, filename: &str, loader: &mut ModuleLoader, self_path: Option<&Path>) -> BindResult
{
    let mut scopes = ScopeTable::new();
    let root_scope = scopes.root();
    let mut type_env: TypeEnv = HashMap::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut primary_stmts: HashSet<NodeId> = HashSet::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut private_names: BTreeSet<String> = BTreeSet::new();
    let dc_aliases = DcAliases::from_module(module);
    let is_init = self_path.is_some_and(|p| p.file_name().is_some_and(|n| n == "__init__.typy"));

    for (idx, stmt) in module.body.iter().enumerate()
    {
        if matches!(&stmt.kind, StmtKind::Import { .. } | StmtKind::ImportFrom { .. })
        {
            if is_init && matches!(&stmt.kind, StmtKind::ImportFrom { level, .. } if *level > 0)
            {
                if let Some(sp) = self_path { let p = snapshot_init_partial_exports(&module.body[..idx], &scopes, root_scope, &type_env, filename, sp); loader.partial_exports.insert(sp.to_path_buf(), p); }
            }
            bind_import_stmt(stmt, &mut scopes, root_scope, &mut type_env, &mut diagnostics, filename, loader);
            continue;
        }
        if let StmtKind::If { test, body, .. } = &stmt.kind
        {
            if crate::analysis::modules::pyi::cond::is_type_checking_guard(test) { for s in body { if matches!(&s.kind, StmtKind::Import { .. } | StmtKind::ImportFrom { .. }) { bind_import_stmt(s, &mut scopes, root_scope, &mut type_env, &mut diagnostics, filename, loader); } } }
            continue;
        }
        if let StmtKind::Assign { target: crate::syntax::ast::Expr { kind: crate::syntax::ast::ExprKind::Name(an), .. }, value, op: None } = &stmt.kind
        { if crate::analysis::decls::legacy_bind::try_bind_special_assign(an, value, stmt.span, &mut scopes, root_scope, &mut type_env, &mut diagnostics, filename) { seen_names.insert(an.clone()); continue; } }
        if let StmtKind::VarDecl { name, type_ann: Some(ann), value: Some(val), is_private, .. } = &stmt.kind
        {
            if crate::analysis::expr::call_stdlib::is_type_alias_ann(ann) { if let Some(tn) = crate::analysis::decls::base_bind::expr_to_type_node(val) { let r = resolve_type_node(&tn, &type_env, &mut diagnostics, filename, &BTreeSet::new(), Some(name)); type_env.insert(name.clone(), r.clone()); scopes.define(root_scope, Symbol::new(name, r, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private)); seen_names.insert(name.clone()); continue; } }
        }
        if let StmtKind::VarDecl { name, is_private: true, .. } = &stmt.kind { private_names.insert(name.clone()); continue; }
        if let Some((name, is_priv, is_func)) = decl_name(stmt)
        {
            let is_ov = matches!(&stmt.kind, StmtKind::FuncDef { decorators, .. } if is_overload_dec(decorators));
            if !is_ov && !seen_names.insert(name.to_string()) { diagnostics.push(Diagnostic::error(filename, stmt.span.line, stmt.span.col, "TY101", format!("Duplicate top-level definition '{name}'"))); continue; }
            if is_ov { continue; }
            primary_stmts.insert(stmt.id);
            if is_priv { private_names.insert(name.to_string()); }
            if !is_func
            {
                let ref_id = if matches!(&stmt.kind, StmtKind::ClassDef { .. }) { make_class_def_id(filename, stmt.span, name) } else { name.to_string() };
                type_env.insert(name.to_string(), TType::TypeRef(ref_id.clone()));
                if ref_id != name { type_env.insert(ref_id.clone(), TType::TypeRef(ref_id)); }
            }
        }
    }

    for stmt in &module.body
    {
        if !primary_stmts.contains(&stmt.id) { continue; }
        let (line, col) = (stmt.span.line, stmt.span.col);
        match &stmt.kind
        {
            StmtKind::TypeAlias { name, type_params, value, is_private, .. } => { let tp: BTreeSet<String> = type_params.iter().cloned().collect(); let r = resolve_type_node(value, &type_env, &mut diagnostics, filename, &tp, Some(name)); type_env.insert(name.clone(), r.clone()); scopes.define(root_scope, Symbol::new(name, r, SymbolKind::TypeAlias, line, col, *is_private)); }
            StmtKind::InterfaceDef { name, type_params, fields, methods, is_private, .. } => { let iface = TType::Interface(resolve_interface(name, type_params, fields, methods, &type_env, &mut diagnostics, filename)); type_env.insert(name.clone(), iface.clone()); scopes.define(root_scope, Symbol::new(name, iface, SymbolKind::Interface, line, col, *is_private)); }
            StmtKind::ClassDef { name, type_params, type_param_specs, bases, keywords, fields, methods, body, decorators, is_private, .. } =>
            {
                if crate::analysis::decls::protocol_bind::is_protocol_base(bases, &type_env)
                {
                    let iface = crate::analysis::decls::protocol_bind::build_protocol_interface(name, type_params, type_param_specs, bases, fields, methods, body, &type_env, &mut diagnostics, filename);
                    type_env.insert(name.clone(), iface.clone()); scopes.define(root_scope, Symbol::new(name, iface, SymbolKind::Interface, line, col, *is_private)); continue;
                }
                if crate::analysis::decls::namedtuple::is_typeddict_base(bases, &type_env)
                {
                    let td = crate::analysis::decls::namedtuple::build_typeddict_class(name, bases, keywords, fields, body, &type_env, &mut diagnostics, filename);
                    type_env.insert(name.clone(), td.clone()); scopes.define(root_scope, Symbol::new(name, TType::Type(Box::new(td)), SymbolKind::Class, line, col, *is_private)); continue;
                }
                let mut cls_t = resolve_class_full(name, type_params, type_param_specs, bases, fields, methods, body, decorators, &type_env, &mut diagnostics, filename, stmt.span, Some(&dc_aliases));
                let def_id = cls_t.def_id.clone();
                crate::analysis::decls::legacy_bind::finalize_special_class(stmt, bases, &mut cls_t, &type_env, &mut diagnostics, filename);
                let cls = TType::Class(cls_t);
                type_env.insert(def_id, cls.clone()); type_env.insert(name.clone(), cls.clone());
                scopes.define(root_scope, Symbol::new(name, TType::Type(Box::new(cls)), SymbolKind::Class, line, col, *is_private));
            }
            _ => {}
        }
    }

    let mut ignored = Vec::new();
    for stmt in &module.body
    {
        if !primary_stmts.contains(&stmt.id) { continue; }
        if let StmtKind::TypeAlias { name, type_params, value, is_private, .. } = &stmt.kind
        {
            if type_env.get(name).is_some_and(contains_type_ref)
            {
                let tp: BTreeSet<String> = type_params.iter().cloned().collect();
                let resolved = resolve_type_node(value, &type_env, &mut ignored, filename, &tp, Some(name));
                type_env.insert(name.clone(), resolved.clone());
                scopes.redefine(root_scope, Symbol::new(name, resolved, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private));
            }
        }
    }

    for stmt in &module.body
    {
        if !primary_stmts.contains(&stmt.id) { continue; }
        if let StmtKind::TypeAlias { name, is_private, .. } = &stmt.kind
        {
            if type_env.get(name).is_some_and(|t| has_unguarded_alias_cycle(name, t, &type_env))
            {
                diagnostics.push(Diagnostic::error(filename, stmt.span.line, stmt.span.col, "TY102", format!("Type alias '{name}' refers to itself directly or through a union")));
                type_env.insert(name.clone(), TType::Error);
                scopes.redefine(root_scope, Symbol::new(name, TType::Error, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private));
            }
        }
    }

    prebind_if_vars(&module.body, &mut scopes, root_scope, &mut type_env, &mut ignored, filename, Some(&dc_aliases));
    let mut pending_ov = HashMap::new();
    for stmt in &module.body
    {
        if let StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, body, decorators, is_async, is_private, .. } = &stmt.kind
        {
            let is_ov = is_overload_dec(decorators);
            if !is_ov && !primary_stmts.contains(&stmt.id) { continue; }
            let empty_tp = BTreeSet::new();
            let mut fn_t = resolve_func_type_with_specs(name, type_params, type_param_specs, params, ret.as_ref(), *is_async, body_has_yield(body), false, false, &type_env, &mut diagnostics, filename, None, &empty_tp);
            fn_t.orderable_tps = infer_orderable_tps(params, body, type_params);
            if let Some(final_f) = attach_overload_or_finalize(&mut pending_ov, name, is_ov, fn_t)
            {
                scopes.define(root_scope, Symbol::new(name, TType::Func(final_f), SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private));
            }
        }
    }
    report_missing_overload_impls(&pending_ov, &module.body, filename, &mut diagnostics);
    propagate_orderable_tps(module, &mut scopes, root_scope);
    BindResult { scopes, root_scope, type_env, private_names, diagnostics }
}
