//! Multi-module `.typy` and `.pyi` stub resolution and caching for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::analysis::_module_fs::{
    bind_typy_fallback, collect_extra_search_roots, find_module_file, find_site_pkg_file,
};
use crate::analysis::_stdlib_stubs::lookup_stdlib_module;
use crate::analysis::checker::CheckResult;
use crate::analysis::pyi_loader::load_pyi_symbols;
use crate::analysis::scope::Symbol;
use crate::diagnostics::Diagnostic;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::ModuleType;

pub use crate::analysis::_module_fs::real_file_path;

/// Source file kind for a loaded module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleKind
{
    Typy, Pyi,
}

/// Exported symbols, types, privacy set, and diagnostics for a loaded module.
#[derive(Debug, Clone)]
pub struct ModuleExports
{
    pub name: String,
    pub symbols: HashMap<String, Symbol>,
    pub type_env: TypeEnv,
    pub private_names: BTreeSet<String>,
    pub source_path: PathBuf,
    pub kind: ModuleKind,
    pub diagnostics: Vec<Diagnostic>,
}

impl ModuleExports
{
    /// Convert these module exports into a `ModuleType` namespace.
    pub fn to_module_type(&self) -> ModuleType
    {
        ModuleType
        {
            name: self.name.clone(),
            members: self.symbols.iter().map(|(k, s)| (k.clone(), s.ty.clone())).collect(),
            types: self.type_env.iter().map(|(k, t)| (k.clone(), t.clone())).collect(),
            private_names: self.private_names.clone(),
        }
    }
}

/// Callback hook allowing a full type checker to check `.typy` dependencies.
pub type CheckTypyFn = fn(&str, &str, &mut ModuleLoader) -> ModuleExports;

/// Resolves, checks/binds, and caches local `.typy` modules and `.pyi` stubs.
#[derive(Debug, Clone, Default)]
pub struct ModuleLoader
{
    pub search_paths: Vec<PathBuf>,
    pub cache: HashMap<PathBuf, ModuleExports>,
    pub partial_exports: HashMap<PathBuf, ModuleExports>,
    pub loading: HashSet<PathBuf>,
    pub checked_files: HashMap<PathBuf, Vec<u8>>,
    pub checked_results: HashMap<PathBuf, CheckResult>,
    pub check_dep: Option<CheckTypyFn>,
    pub pkg_depth: Option<usize>,
    pub broken_stubs: HashSet<PathBuf>,
}

impl ModuleLoader
{
    /// Create a new `ModuleLoader` with the given search paths.
    pub fn new(search_paths: &[PathBuf]) -> Self
    {
        let paths = search_paths.iter().map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())).collect();
        Self { search_paths: paths, ..Default::default() }
    }

    /// Locate the `.typy` or `.pyi` file for an import, or `None` if not found.
    pub fn resolve_path(&self, module: &str, level: usize, from_file: Option<&str>) -> Option<PathBuf>
    {
        self.resolve_path_with_origin(module, level, from_file).map(|(p, _)| p)
    }

    /// Locate a module file along with whether it came from third-party `site-packages` (`#177`).
    pub fn resolve_path_with_origin(&self, module: &str, level: usize, from_file: Option<&str>) -> Option<(PathBuf, bool)>
    {
        let from_path = real_file_path(from_file);
        let from_dir = from_path.as_deref().and_then(Path::parent);
        if level > 0
        {
            let mut base = from_dir?.to_path_buf();
            for _ in 0..(level - 1) { base = base.parent()?.to_path_buf(); }
            if module.is_empty() { return ["__init__.typy", "__init__.pyi"].iter().map(|n| base.join(n)).find(|p| p.is_file()).map(|p| (p, false)); }
            for part in module.split('.') { base.push(part); }
            return find_module_file(&base).map(|p| (p, false));
        }
        if module.is_empty() { return None; }
        let mut roots: Vec<&Path> = from_dir.into_iter().collect();
        for sp in &self.search_paths { roots.push(sp.as_path()); }
        for root in roots
        {
            let mut base = root.to_path_buf();
            for part in module.split('.') { base.push(part); }
            if let Some(found) = find_module_file(&base) { return Some((found, false)); }
        }
        let parts: Vec<&str> = module.split('.').collect();
        for extra in collect_extra_search_roots(from_dir) { if let Some(found) = find_site_pkg_file(&extra, &parts) { return Some((found, true)); } }
        None
    }

    /// Resolve and load a module, caching results and detecting circular imports (`TY103`).
    pub fn resolve(
        &mut self, module: &str, level: usize, from_file: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>, line: usize, col: usize,
    ) -> Option<ModuleExports>
    {
        let Some((target, is_third_party)) = self.resolve_path_with_origin(module, level, from_file) else
        {
            if level == 0 { return lookup_stdlib_module(module); }
            return None;
        };
        let resolved = std::fs::canonicalize(&target).unwrap_or(target);
        if self.broken_stubs.contains(&resolved) { return None; }
        if let Some(cached) = self.cache.get(&resolved) { return Some(cached.clone()); }
        if self.loading.contains(&resolved)
        {
            if module.is_empty()
            {
                if let Some(partial) = self.partial_exports.get(&resolved) { return Some(partial.clone()); }
            }
            let err_file = from_file.unwrap_or("<input>");
            diagnostics.push(Diagnostic::error(err_file, line, col, "TY103", format!("Circular import involving '{module}'")));
            return None;
        }
        let mod_name = if module.is_empty()
        {
            resolved.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        else { module.to_string() };
        let exports = if resolved.extension().is_some_and(|e| e == "typy")
        {
            let prev_d = self.pkg_depth;
            self.pkg_depth = Some(crate::analysis::_import_probe::child_pkg_depth(prev_d, module, level, &resolved));
            let exp = self.load_typy(&resolved, mod_name);
            self.pkg_depth = prev_d;
            exp
        }
        else
        {
            let exp = self.load_pyi(&resolved, mod_name);
            if is_third_party && !exp.diagnostics.is_empty() { self.broken_stubs.insert(resolved); return None; }
            exp
        };
        self.cache.insert(resolved, exports.clone());
        Some(exports)
    }

    fn load_typy(&mut self, resolved: &Path, mod_name: String) -> ModuleExports
    {
        self.loading.insert(resolved.to_path_buf());
        let resolved_str = resolved.to_string_lossy().into_owned();
        let exports = match std::fs::read_to_string(resolved)
        {
            Ok(src) => if let Some(check_fn) = self.check_dep
            {
                let mut exp = check_fn(&src, &resolved_str, self);
                exp.name = mod_name;
                exp
            }
            else { bind_typy_fallback(self, &src, &resolved_str, resolved, mod_name) },
            Err(_) => ModuleExports
            {
                name: mod_name, symbols: HashMap::new(), type_env: HashMap::new(),
                private_names: BTreeSet::new(), source_path: resolved.to_path_buf(),
                kind: ModuleKind::Typy,
                diagnostics: vec![Diagnostic::error(&resolved_str, 1, 1, "TY001", "Failed to read .typy module")],
            },
        };
        self.loading.remove(resolved);
        exports
    }

    fn load_pyi(&self, resolved: &Path, mod_name: String) -> ModuleExports
    {
        let (symbols, type_env, diagnostics) = load_pyi_symbols(resolved);
        ModuleExports
        {
            name: mod_name, symbols, type_env, private_names: BTreeSet::new(),
            source_path: resolved.to_path_buf(), kind: ModuleKind::Pyi, diagnostics,
        }
    }
}
