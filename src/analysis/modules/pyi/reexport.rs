//! `.pyi` re-exports (`#242`), dotted prefix import merging (`#240`), and `__init__.typy` partial exports (`#241`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::analysis::decls::decl_bind::{resolve_class_full, resolve_func_type_full};
use crate::analysis::modules::loader::{ModuleExports, ModuleKind, ModuleLoader};
use crate::analysis::modules::untyped_probe::{merge_module_types, warn_if_missing_module, wrap_dotted_module};
use crate::analysis::scope::{ScopeId, ScopeTable, Symbol, SymbolKind};
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, VarKind};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ModuleType, TType};

fn resolve_pyi_sibling(stub_path: &Path, module: &str, level: usize) -> Option<PathBuf>
{
    if level == 0 { return None; }
    let mut base = stub_path.parent()?.to_path_buf();
    for _ in 0..(level - 1) { base = base.parent()?.to_path_buf(); }
    if module.is_empty() { let p = base.join("__init__.pyi"); return p.is_file().then_some(p); }
    for part in module.split('.') { base.push(part); }
    let mut file_p = base.as_os_str().to_os_string(); file_p.push(".pyi");
    let fp = PathBuf::from(file_p);
    if fp.is_file() { return Some(fp); }
    let init_p = base.join("__init__.pyi"); init_p.is_file().then_some(init_p)
}

fn extract_all_names(stmts: &[Stmt]) -> Vec<(String, usize, usize)>
{
    let mut out = Vec::new();
    for s in stmts
    {
        let (val_opt, line, col) = match &s.kind
        {
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, op: None } if n == "__all__" => (Some(value), s.span.line, s.span.col),
            StmtKind::VarDecl { name, value: Some(v), .. } if name == "__all__" => (Some(v), s.span.line, s.span.col),
            _ => (None, s.span.line, s.span.col),
        };
        if let Some(Expr { kind: ExprKind::List(es) | ExprKind::Tuple(es), .. }) = val_opt
        {
            for e in es { if let ExprKind::Str(n) = &e.kind { out.push((n.clone(), line, col)); } }
        }
    }
    out
}

/// Populate symbols and `type_env` from `import` / `from ... import` in `.pyi` stubs using `loader` (`#242`, `#294`).
pub(super) fn collect_pyi_imports_with_loader(
    stmts: &[Stmt], stub_path: Option<&Path>, filename: &str,
    symbols: &mut HashMap<String, Symbol>, type_env: &mut TypeEnv,
    seen: &mut HashSet<PathBuf>, loader: &mut ModuleLoader,
)
{
    let mut ignored = Vec::new();
    for stmt in stmts
    {
        let (line, col) = (stmt.span.line, stmt.span.col);
        match &stmt.kind
        {
            StmtKind::Import { names } => for (n, al) in names
            {
                if n == "*" { continue; }
                let bound = al.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n));
                if let Some(exp) = loader.resolve(n, 0, Some(filename), &mut ignored, line, col)
                {
                    let mt = TType::Module(exp.to_module_type());
                    type_env.insert(bound.to_string(), mt.clone());
                    symbols.entry(bound.to_string()).or_insert_with(|| Symbol::new(bound, mt, SymbolKind::Import, line, col, false));
                }
                else
                {
                    symbols.entry(bound.to_string()).or_insert_with(|| Symbol::new(bound, TType::Unknown, SymbolKind::Import, line, col, false));
                }
            },
            StmtKind::ImportFrom { module: m, names, level } =>
            {
                let loaded = if *level > 0
                {
                    stub_path.and_then(|sp| resolve_pyi_sibling(sp, m, *level)).and_then(|p|
                    {
                        let canon = std::fs::canonicalize(&p).unwrap_or(p);
                        if !seen.insert(canon.clone()) { return None; }
                        let res = crate::analysis::modules::pyi::load_pyi_inner_with_loader(&canon, seen, loader);
                        seen.remove(&canon); Some(res)
                    })
                }
                else { loader.resolve(m, 0, Some(filename), &mut ignored, line, col).map(|exp| (exp.symbols, exp.type_env, exp.diagnostics)) };
                let (sib_syms, sib_env) = loaded.map(|(s, t, _)| (s, t)).unwrap_or_default();
                for (n, al) in names
                {
                    if n == "*"
                    {
                        for (sn, so) in &sib_syms { if !sn.starts_with('_') { symbols.entry(sn.clone()).or_insert_with(|| so.clone()); if let Some(t) = sib_env.get(sn) { type_env.entry(sn.clone()).or_insert_with(|| t.clone()); } } }
                        continue;
                    }
                    let bound = al.as_deref().unwrap_or(n);
                    if let Some(t) = sib_env.get(n) { type_env.insert(bound.to_string(), t.clone()); }
                    else if let Some(so) = sib_syms.get(n) { if let TType::Type(inner) = &so.ty { type_env.insert(bound.to_string(), (**inner).clone()); } }
                    for (ek, ev) in &sib_env { if ek.contains('#') { type_env.entry(ek.clone()).or_insert_with(|| ev.clone()); } }
                    let sym = sib_syms.get(n).map(|so| Symbol::new(bound, so.ty.clone(), so.kind, line, col, false)).unwrap_or_else(|| Symbol::new(bound, TType::Unknown, SymbolKind::Import, line, col, false));
                    symbols.entry(bound.to_string()).or_insert(sym);
                }
            }
            _ => {}
        }
    }
    for (n, line, col) in extract_all_names(stmts)
    {
        symbols.entry(n.clone()).or_insert_with(|| Symbol::new(n, TType::Unknown, SymbolKind::Let, line, col, false));
    }
}

/// Resolve and merge every prefix (`a`, `a.b`, `a.b.c`) for dotted `import a.b.c` (`#240`).
pub(crate) fn bind_dotted_import(
    bound: &str, name: &str, filename: &str, line: usize, col: usize,
    loader: &mut ModuleLoader, diagnostics: &mut Vec<Diagnostic>,
) -> Option<ModuleType>
{
    let parts: Vec<&str> = name.split('.').collect();
    let mut acc: Option<ModuleType> = None;
    for i in 0..parts.len()
    {
        let prefix = parts[..=i].join(".");
        if let Some(exp) = loader.resolve(&prefix, 0, Some(filename), diagnostics, line, col)
        {
            for d in &exp.diagnostics { if !diagnostics.contains(d) { diagnostics.push(d.clone()); } }
            let layer = if i == 0 { exp.to_module_type() } else { wrap_dotted_module(bound, &prefix, exp.to_module_type()) };
            acc = Some(match acc { Some(prev) => merge_module_types(&prev, &layer), None => layer });
        }
        else if i + 1 == parts.len() { warn_if_missing_module(&prefix, filename, &loader.search_paths, line, col, diagnostics); }
    }
    acc
}

/// Snapshot declarations appearing before `from . import ...` in `__init__.typy` (`#241`).
pub(crate) fn snapshot_init_partial_exports(
    preceding: &[Stmt], scopes: &ScopeTable, root: ScopeId, type_env: &TypeEnv, filename: &str, self_path: &Path,
) -> ModuleExports
{
    let empty_tp = BTreeSet::new();
    let mut symbols: HashMap<String, Symbol> = scopes.symbols(root).cloned().unwrap_or_default();
    let (mut p_env, mut private_names, mut ignored) = (type_env.clone(), BTreeSet::new(), Vec::new());
    for s in preceding
    {
        match &s.kind
        {
            StmtKind::VarDecl { kind, name, type_ann, value, is_private } =>
            {
                let ty = if let Some(ann) = type_ann { resolve_type_node(ann, &p_env, &mut ignored, filename, &empty_tp, None) }
                else if let Some(v) = value
                {
                    match &v.kind
                    {
                        ExprKind::Int(_) => TType::int(), ExprKind::Float(_) => TType::float(),
                        ExprKind::Str(_) | ExprKind::RawPyStr(_) => TType::str(), ExprKind::Bool(_) => TType::bool(),
                        ExprKind::Bytes(_) => TType::bytes(), ExprKind::NoneLit => TType::none(),
                        _ => TType::Unknown,
                    }
                }
                else { TType::Unknown };
                let sk = if *kind == VarKind::Const { SymbolKind::Const } else { SymbolKind::Let };
                if *is_private { private_names.insert(name.clone()); }
                symbols.entry(name.clone()).or_insert_with(|| Symbol::new(name, ty, sk, s.span.line, s.span.col, *is_private));
            }
            StmtKind::FuncDef { name, type_params, params, ret, is_async, is_private, .. } =>
            {
                let ft = resolve_func_type_full(name, type_params, params, ret.as_ref(), *is_async, false, false, &p_env, &mut ignored, filename, None, &empty_tp);
                if *is_private { private_names.insert(name.clone()); }
                symbols.entry(name.clone()).or_insert_with(|| Symbol::new(name, TType::Func(ft), SymbolKind::Func, s.span.line, s.span.col, *is_private));
            }
            StmtKind::ClassDef { name, type_params, type_param_specs, bases, fields, methods, body, decorators, is_private, .. } =>
            {
                let c = resolve_class_full(name, type_params, type_param_specs, bases, fields, methods, body, decorators, &p_env, &mut ignored, filename, s.span, None);
                let did = c.def_id.clone();
                let ct = TType::Class(c);
                p_env.entry(did).or_insert_with(|| ct.clone());
                p_env.entry(name.clone()).or_insert_with(|| ct.clone());
                if *is_private { private_names.insert(name.clone()); }
                symbols.entry(name.clone()).or_insert_with(|| Symbol::new(name, TType::Type(Box::new(ct)), SymbolKind::Class, s.span.line, s.span.col, *is_private));
            }
            _ => {}
        }
    }
    let mut sym_tys: Vec<&mut TType> = symbols.values_mut().map(|s| &mut s.ty).collect();
    crate::types::unfold::qualify_exports(&mut sym_tys, &mut p_env, filename);
    let mod_name = self_path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ModuleExports { name: mod_name, symbols, type_env: p_env, private_names, source_path: self_path.to_path_buf(), kind: ModuleKind::Typy, diagnostics: Vec::new() }
}
