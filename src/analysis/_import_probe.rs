//! Probe filesystem / stdlib / virtualenv for untyped Python modules (`#120`).

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::analysis::_module_fs::{collect_extra_search_roots, real_file_path};
use crate::codegen::_stdlib::is_stdlib_module;
use crate::diagnostics::Diagnostic;
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

fn has_py_module(root: &Path, parts: &[&str]) -> bool
{
    if parts.is_empty() { return false; }
    let mut base = root.to_path_buf();
    for part in parts { base.push(part); }
    let mut py = OsString::from(base.as_os_str());
    py.push(".py");
    PathBuf::from(py).is_file() || base.join("__init__.py").is_file() || base.is_dir()
}

/// Return `true` if `module` is a known stdlib module or exists as a `.py` file / package dir.
pub(super) fn is_known_untyped_module(module: &str, from_file: Option<&str>, search_paths: &[PathBuf]) -> bool
{
    let parts: Vec<&str> = module.split('.').filter(|s| !s.is_empty()).collect();
    let Some(root_name) = parts.first().copied() else { return false; };
    if is_stdlib_module(root_name) { return true; }
    let from_dir = real_file_path(from_file).and_then(|p| p.parent().map(Path::to_path_buf));
    if let Some(ref d) = from_dir { if has_py_module(d, &parts) { return true; } }
    for sp in search_paths { if has_py_module(sp, &parts) { return true; } }
    for extra in collect_extra_search_roots(from_dir.as_deref()) { if has_py_module(&extra, &parts) { return true; } }
    false
}

/// Emit `TY104` warning when an absolute import (`level == 0`) cannot be found anywhere.
pub(super) fn warn_if_missing_module(
    module: &str, from_file: &str, search_paths: &[PathBuf], line: usize, col: usize, diagnostics: &mut Vec<Diagnostic>,
)
{
    if module.is_empty() || is_known_untyped_module(module, Some(from_file), search_paths) { return; }
    diagnostics.push(Diagnostic::warning(
        from_file, line, col, "TY104",
        format!("Cannot resolve module '{module}' (no project file, stub, or stdlib match)"),
    ));
}

pub(crate) fn contains_type_ref(ty: &TType) -> bool
{
    match ty
    {
        TType::TypeRef(_) => true,
        TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => contains_type_ref(e),
        TType::Dict(k, v) => contains_type_ref(k) || contains_type_ref(v),
        TType::Tuple { elems, .. } | TType::Union(elems) => elems.iter().any(contains_type_ref),
        TType::TypedDict(s) => s.fields.iter().any(|f| contains_type_ref(&f.ty)),
        TType::Func(f) => f.params.iter().any(|p| contains_type_ref(&p.ty)) || contains_type_ref(&f.ret),
        _ => false,
    }
}

fn is_unguarded_cycle(start: &str, cur: &TType, env: &TypeEnv, seen: &mut HashSet<String>) -> bool
{
    match cur
    {
        TType::TypeRef(r) =>
        {
            if r == start { return true; }
            if !seen.insert(r.clone()) { return false; }
            let hit = env.get(r).is_some_and(|t| is_unguarded_cycle(start, t, env, seen));
            seen.remove(r);
            hit
        }
        TType::Union(ms) => ms.iter().any(|m| is_unguarded_cycle(start, m, env, seen)),
        _ => false,
    }
}

/// Detect and break unguarded cyclic type aliases (`type U = dict[str, int] | U`).
pub(crate) fn has_unguarded_alias_cycle(name: &str, ty: &TType, env: &TypeEnv) -> bool
{
    let mut seen = HashSet::new();
    seen.insert(name.to_string());
    is_unguarded_cycle(name, ty, env, &mut seen)
}
