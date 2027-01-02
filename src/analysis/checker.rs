//! Static type checker entry points and two-pass module checking for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::analysis::decls::dataclass::{is_dc_dec, synthesize_dataclass, DcAliases};
use crate::analysis::decls::decl_check::{check_class_body, check_class_body_immediate, check_class_header, check_func_body, check_func_header};
use crate::analysis::decls::inherit_check::check_interface_def;
use crate::analysis::dep_order::ModuleDeps;
use crate::analysis::modules::fs_resolve::resolve_func_refs;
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
    let mut res = check_source_with_loader(src, filename, loader);
    let mut symbols: HashMap<String, Symbol> = res.symbols.iter().map(|(k, s)|
    {
        let ty = match &s.ty { TType::Func(fn_t) => TType::Func(resolve_func_refs(fn_t, &res.type_env)), other => other.clone() };
        (k.clone(), Symbol::new(&s.name, ty, s.kind, s.line, s.col, s.is_private))
    }).collect();
    let mod_uid = real_file_path(Some(filename)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| filename.to_string());
    let mut sym_tys: Vec<&mut TType> = symbols.values_mut().map(|s| &mut s.ty).collect();
    crate::types::unfold::qualify_exports(&mut sym_tys, &mut res.type_env, &mod_uid);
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
    ctx.dc_aliases = DcAliases::from_module(&module);
    ctx.module_deps = ModuleDeps::from_module(&module);
    register_dataclasses(&module, &mut ctx);
    let mut seen_decls: HashSet<String> = HashSet::new();
    let mut deferred_funcs = Vec::new();
    let mut deferred_classes = Vec::new();

    // Pass 1: headers, decorators, runtime execution order (`#77`), and module-level statements.
    for stmt in &module.body
    {
        ctx.checking_top_level = true;
        match &stmt.kind
        {
            StmtKind::Import { names } => for (n, a) in names { if n != "*" { ctx.runtime_defined.insert(a.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n)).to_string()); } },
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
            StmtKind::ClassDef { name, .. } =>
            {
                if !matches!(ctx.type_env.get(name), Some(TType::TypedDict(_) | TType::Interface(_))) && seen_decls.insert(name.clone()) { check_class_header(stmt, &mut ctx); check_class_body_immediate(stmt, &mut ctx, loader); deferred_classes.push(stmt); }
                ctx.runtime_defined.insert(name.clone());
            }
            StmtKind::FuncDef { name, decorators, .. } =>
            {
                if crate::analysis::decls::overload_bind::is_overload_dec(decorators) { check_func_header(stmt, &mut ctx, None, &[]); }
                else if seen_decls.insert(name.clone()) { check_func_header(stmt, &mut ctx, None, &[]); deferred_funcs.push(stmt); }
                ctx.runtime_defined.insert(name.clone());
            }
            StmtKind::InterfaceDef { name, .. } => { check_interface_def(stmt, &mut ctx); ctx.runtime_defined.insert(name.clone()); }
            StmtKind::TypeAlias { name, .. } => { ctx.runtime_defined.insert(name.clone()); }
            StmtKind::VarDecl { name, .. } => { check_stmt(stmt, &mut ctx, loader); ctx.runtime_defined.insert(name.clone()); }
            StmtKind::If { test, .. } if crate::analysis::modules::pyi::cond::is_type_checking_guard(test) => {}
            StmtKind::Assign { target: crate::syntax::ast::Expr { kind: crate::syntax::ast::ExprKind::Name(an), .. }, value, op: None }
                if matches!(ctx.scopes.lookup_local(ctx.scope, an).map(|s| s.kind), Some(SymbolKind::Class | SymbolKind::TypeAlias))
                    && (crate::analysis::decls::namedtuple::try_parse_newtype(an, value, stmt.span, &ctx.type_env, &mut Vec::new(), &ctx.filename).is_some()
                        || crate::analysis::decls::namedtuple::try_parse_legacy_tv(an, value, &ctx.type_env, &mut Vec::new(), &ctx.filename).is_some()) =>
                { ctx.runtime_defined.insert(an.clone()); }
            _ => check_stmt(stmt, &mut ctx, loader),
        }
    }
    ctx.checking_top_level = false;

    // Pass 2: check deferred function/class bodies with full module-level visibility (`#103`).
    for stmt in deferred_funcs { check_func_body(stmt, &mut ctx, loader, None, &[]); }
    for stmt in deferred_classes { check_class_body(stmt, &mut ctx, loader); }

    let symbols = ctx.scopes.symbols(ctx.scope).cloned().unwrap_or_default();
    let mut private_names = bound.private_names;
    for (name, sym) in &symbols { if sym.is_private { private_names.insert(name.clone()); } }
    ctx.diagnostics.sort_by(|a, b| (a.file != filename).cmp(&(b.file != filename)).then_with(|| a.file.cmp(&b.file)).then_with(|| a.line.cmp(&b.line)).then_with(|| a.col.cmp(&b.col)));
    let res = CheckResult { module, diagnostics: ctx.diagnostics, type_env: ctx.type_env, expr_types: ctx.expr_types, var_types: ctx.var_types, symbols, private_names, exhausted_matches: ctx.exhausted_matches };
    if let Some(sp) = self_path { loader.checked_results.entry(sp.to_path_buf()).or_insert_with(|| res.clone()); }
    res
}

fn register_dataclasses(module: &ModuleNode, ctx: &mut CheckContext) { register_dc_stmts(&module.body, ctx); }

fn register_dc_stmts(stmts: &[crate::syntax::ast::Stmt], ctx: &mut CheckContext)
{
    for stmt in stmts
    {
        if let StmtKind::If { body, orelse, .. } = &stmt.kind
        {
            if !orelse.is_empty() { register_dc_stmts(body, ctx); register_dc_stmts(orelse, ctx); }
            continue;
        }
        let StmtKind::ClassDef { name, methods, body, decorators, is_private, .. } = &stmt.kind else { continue; };
        register_dc_stmts(body, ctx);
        let has_dc = decorators.iter().any(|d| is_dc_dec(d, &ctx.dc_aliases));
        let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
        let did = crate::analysis::decls::decl_bind::make_class_def_id(&ctx.filename, stmt.span, name);
        let Some(TType::Class(mut cls_t)) = ctx.type_env.get(&did).or_else(|| ctx.type_env.get(name)).cloned() else { continue; };
        synthesize_dataclass(stmt, &mut cls_t, has_dc, has_init, ctx);
        let ct = TType::Class(cls_t);
        ctx.type_env.insert(did.clone(), ct.clone());
        let (out_t, ln, co, pr) = match ctx.type_env.get(name).cloned()
        {
            Some(TType::Union(ms)) =>
            {
                let u = crate::types::typesys::make_union(ms.into_iter().map(|m| match m { TType::Class(c) if c.def_id == did => ct.clone(), o => o }).collect());
                let (l, c, p) = ctx.scopes.lookup_local(ctx.scope, name).map_or((stmt.span.line, stmt.span.col, *is_private), |s| (s.line, s.col, s.is_private));
                (u, l, c, p)
            }
            _ => (ct, stmt.span.line, stmt.span.col, *is_private),
        };
        ctx.type_env.insert(name.clone(), out_t.clone());
        ctx.scopes.redefine(ctx.scope, Symbol::new(name, TType::Type(Box::new(out_t)), SymbolKind::Class, ln, co, pr));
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
