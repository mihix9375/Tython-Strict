//! Static type checker entry points and user-decorator checking for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::analysis::_decl_check::{check_class_def, check_func_def, check_interface_def, is_named_dec};
use crate::analysis::_init_check::collect_dataclass_info;
use crate::analysis::_module_fs::resolve_func_refs;
use crate::analysis::binder::bind_module;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::module_loader::{real_file_path, ModuleExports, ModuleKind, ModuleLoader};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_stmt;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{ModuleNode, NodeId, StmtKind};
use crate::syntax::parse_source;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::TType;

pub(crate) use crate::analysis::_dec_apply::apply_decorators;

/// Result of type-checking a Tython `ModuleNode` or source string.
#[derive(Debug, Clone)]
pub struct CheckResult
{
    pub module: ModuleNode,
    pub diagnostics: Vec<Diagnostic>,
    pub type_env: TypeEnv,
    pub expr_types: HashMap<NodeId, TType>,
    pub var_types: HashMap<NodeId, TType>,
    pub symbols: HashMap<String, Symbol>,
    pub private_names: BTreeSet<String>,
    pub exhausted_matches: HashSet<NodeId>,
}

/// Callback used by `ModuleLoader` to fully type-check `.typy` dependencies.
pub fn check_typy_dep(src: &str, filename: &str, loader: &mut ModuleLoader) -> ModuleExports
{
    let res = check_source_with_loader(src, filename, loader);
    let symbols = res.symbols.iter().map(|(k, s)|
    {
        let ty = match &s.ty { TType::Func(fn_t) => TType::Func(resolve_func_refs(fn_t, &res.type_env)), other => other.clone() };
        (k.clone(), Symbol::new(&s.name, ty, s.kind, s.line, s.col, s.is_private))
    }).collect();
    let mod_name = Path::new(filename).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    ModuleExports
    {
        name: mod_name, symbols, type_env: res.type_env, private_names: res.private_names,
        source_path: PathBuf::from(filename), kind: ModuleKind::Typy, diagnostics: res.diagnostics,
    }
}

/// Bind and strictly type-check a parsed `ModuleNode`.
pub fn check_module(module: ModuleNode, filename: &str, loader: &mut ModuleLoader) -> CheckResult
{
    let self_path = real_file_path(Some(filename));
    let added = self_path.as_ref().is_some_and(|p| loader.loading.insert(p.clone()));
    let prev_check = loader.check_dep;
    loader.check_dep = Some(check_typy_dep);
    let res = run_check(module, filename, loader, self_path.as_deref());
    loader.check_dep = prev_check;
    if added { if let Some(ref p) = self_path { loader.loading.remove(p); } }
    res
}

fn run_check(module: ModuleNode, filename: &str, loader: &mut ModuleLoader, self_path: Option<&Path>) -> CheckResult
{
    let bound = bind_module(&module, filename, loader, Some(check_typy_dep));
    let mut ctx = CheckContext::new(filename, bound.scopes, bound.root_scope, bound.type_env, bound.diagnostics);
    register_dataclasses(&module, &mut ctx);
    let mut seen_decls: HashSet<String> = HashSet::new();

    for stmt in &module.body
    {
        ctx.checking_top_level = true;
        match &stmt.kind
        {
            StmtKind::Import { names } => for (n, a) in names
            {
                if n != "*" { ctx.runtime_defined.insert(a.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n)).to_string()); }
            },
            StmtKind::ImportFrom { names, .. } => for (n, a) in names
            {
                if n == "*"
                {
                    if let Some(syms) = ctx.scopes.symbols(ctx.scope)
                    {
                        let imps: Vec<String> = syms.iter().filter(|(_, s)| s.kind == SymbolKind::Import).map(|(k, _)| k.clone()).collect();
                        ctx.runtime_defined.extend(imps);
                    }
                }
                else { ctx.runtime_defined.insert(a.as_deref().unwrap_or(n.as_str()).to_string()); }
            },
            StmtKind::ClassDef { name, .. } => { if seen_decls.insert(name.clone()) { check_class_def(stmt, &mut ctx, loader); } ctx.runtime_defined.insert(name.clone()); }
            StmtKind::FuncDef { name, .. } => { if seen_decls.insert(name.clone()) { check_func_def(stmt, &mut ctx, loader, None, &[]); } ctx.runtime_defined.insert(name.clone()); }
            StmtKind::InterfaceDef { name, .. } => { check_interface_def(stmt, &mut ctx); ctx.runtime_defined.insert(name.clone()); }
            StmtKind::TypeAlias { name, .. } => { ctx.runtime_defined.insert(name.clone()); }
            StmtKind::VarDecl { name, .. } => { check_stmt(stmt, &mut ctx, loader); ctx.runtime_defined.insert(name.clone()); }
            _ => check_stmt(stmt, &mut ctx, loader),
        }
    }
    ctx.checking_top_level = false;

    let symbols = ctx.scopes.symbols(ctx.scope).cloned().unwrap_or_default();
    let mut private_names = bound.private_names;
    for (name, sym) in &symbols { if sym.is_private { private_names.insert(name.clone()); } }
    let res = CheckResult
    {
        module, diagnostics: ctx.diagnostics, type_env: ctx.type_env, expr_types: ctx.expr_types,
        var_types: ctx.var_types, symbols, private_names, exhausted_matches: ctx.exhausted_matches,
    };
    if let Some(sp) = self_path { loader.checked_results.entry(sp.to_path_buf()).or_insert_with(|| res.clone()); }
    res
}

fn register_dataclasses(module: &ModuleNode, ctx: &mut CheckContext)
{
    for stmt in &module.body
    {
        let StmtKind::ClassDef { name, methods, decorators, .. } = &stmt.kind else { continue; };
        let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
        if has_init || !decorators.iter().any(|d| is_named_dec(d, "dataclass")) { continue; }
        if let Some(TType::Class(mut cls_t)) = ctx.type_env.get(name).cloned()
        {
            let (params, frozen) = collect_dataclass_info(&cls_t, &ctx.type_env);
            if frozen && !cls_t.is_frozen { cls_t.is_frozen = true; ctx.type_env.insert(name.clone(), TType::Class(cls_t)); }
            ctx.dataclass_params.insert(name.clone(), params);
        }
    }
}

/// Parse and strictly type-check a Tython source string using an existing `ModuleLoader`.
pub fn check_source_with_loader(source: &str, filename: &str, loader: &mut ModuleLoader) -> CheckResult
{
    match parse_source(source, filename)
    {
        Ok(module) => check_module(module, filename, loader),
        Err(diags) => CheckResult
        {
            module: ModuleNode { body: Vec::new() }, diagnostics: diags,
            type_env: HashMap::new(), expr_types: HashMap::new(), var_types: HashMap::new(),
            symbols: HashMap::new(), private_names: BTreeSet::new(), exhausted_matches: HashSet::new(),
        },
    }
}

/// Parse and strictly type-check a Tython source string with a fresh default `ModuleLoader`.
pub fn check_source(source: &str, filename: &str) -> CheckResult
{
    let mut loader = ModuleLoader::default();
    check_source_with_loader(source, filename, &mut loader)
}
