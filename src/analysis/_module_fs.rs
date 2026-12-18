//! Filesystem path resolution and fallback `.typy` binding helpers for `ModuleLoader`.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::analysis::binder::bind_module;
use crate::analysis::module_loader::{ModuleExports, ModuleKind, ModuleLoader};
use crate::analysis::scope::Symbol;
use crate::syntax::parse_source;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{FuncType, ParamType, TType};

/// Return resolved `PathBuf` if `from_file` refers to a real file location, else `None`.
pub fn real_file_path(from_file: Option<&str>) -> Option<PathBuf>
{
    let raw = from_file?;
    if raw.is_empty() || (raw.starts_with('<') && raw.ends_with('>')) { return None; }
    let p = Path::new(raw);
    if p.is_file() { return Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())); }
    if p.is_absolute()
    {
        if let (Some(parent), Some(fname)) = (p.parent(), p.file_name())
        {
            if parent.is_dir()
            {
                let canon_parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
                return Some(canon_parent.join(fname));
            }
        }
    }
    None
}

fn with_suffix(base: &Path, ext: &str) -> PathBuf
{
    let mut os = OsString::from(base.as_os_str());
    os.push(ext);
    PathBuf::from(os)
}

pub(super) fn find_module_file(base: &Path) -> Option<PathBuf>
{
    [
        with_suffix(base, ".typy"),
        base.join("__init__.typy"),
        with_suffix(base, ".pyi"),
        base.join("__init__.pyi"),
    ]
    .into_iter()
    .find(|c| c.is_file())
}

pub(crate) fn resolve_func_refs(fn_t: &FuncType, type_env: &TypeEnv) -> FuncType
{
    let params = fn_t.params.iter().map(|p|
    {
        let ty = match &p.ty
        {
            TType::TypeRef(name) => type_env.get(name).cloned().unwrap_or_else(|| p.ty.clone()),
            _ => p.ty.clone(),
        };
        ParamType { name: p.name.clone(), ty, has_default: p.has_default }
    }).collect();
    let ret = match fn_t.ret.as_ref()
    {
        TType::TypeRef(name) => type_env.get(name).cloned().unwrap_or_else(|| (*fn_t.ret).clone()),
        other => other.clone(),
    };
    FuncType { params, ret: Box::new(ret), type_params: fn_t.type_params.clone() }
}

pub(super) fn bind_typy_fallback(
    loader: &mut ModuleLoader,
    src: &str,
    filename: &str,
    resolved: &Path,
    mod_name: String,
) -> ModuleExports
{
    let module = match parse_source(src, filename)
    {
        Ok(m) => m,
        Err(diags) => return ModuleExports
        {
            name: mod_name, symbols: HashMap::new(), type_env: HashMap::new(),
            private_names: BTreeSet::new(), source_path: resolved.to_path_buf(),
            kind: ModuleKind::Typy, diagnostics: diags,
        },
    };
    let bound = bind_module(&module, filename, loader, None);
    let mut symbols = HashMap::new();
    if let Some(root_syms) = bound.scopes.symbols(bound.root_scope)
    {
        for (k, s) in root_syms
        {
            let ty = match &s.ty
            {
                TType::Func(fn_t) => TType::Func(resolve_func_refs(fn_t, &bound.type_env)),
                other => other.clone(),
            };
            symbols.insert(k.clone(), Symbol::new(&s.name, ty, s.kind, s.line, s.col, s.is_private));
        }
    }
    ModuleExports
    {
        name: mod_name, symbols, type_env: bound.type_env, private_names: bound.private_names,
        source_path: resolved.to_path_buf(), kind: ModuleKind::Typy, diagnostics: bound.diagnostics,
    }
}
