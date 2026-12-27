//! Probe filesystem / stdlib / virtualenv for untyped Python modules (`#120`).

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::analysis::_module_fs::{collect_extra_search_roots, real_file_path};
use crate::util::stdlib_names::is_stdlib_module;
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
    let mut pyi = OsString::from(base.as_os_str());
    pyi.push(".pyi");
    PathBuf::from(py).is_file() || PathBuf::from(pyi).is_file()
        || base.join("__init__.py").is_file() || base.join("__init__.pyi").is_file() || base.is_dir()
}

fn probe_stdlib_submodule(module: &str) -> bool
{
    static SUB_CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, bool>>> = std::sync::OnceLock::new();
    let cache = SUB_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(g) = cache.lock() { if let Some(&v) = g.get(module) { return v; } }
    let ok = crate::util::python_cmd::find_python_command().and_then(|py|
    {
        let script = "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec(sys.argv[1]) is not None else 1)";
        std::process::Command::new(&py.program).args(&py.prefix_args).arg("-c").arg(script).arg(module).output().ok()
    }).map_or(true, |o| o.status.success());
    if let Ok(mut g) = cache.lock() { g.insert(module.to_string(), ok); }
    ok
}

/// Return `true` if `module` is a known stdlib module or exists as a `.py`/`.pyi` file / package dir.
pub(super) fn is_known_untyped_module(module: &str, from_file: Option<&str>, search_paths: &[PathBuf]) -> bool
{
    let parts: Vec<&str> = module.split('.').filter(|s| !s.is_empty()).collect();
    let Some(root_name) = parts.first().copied() else { return false; };
    if is_stdlib_module(root_name)
    {
        if parts.len() == 1 || crate::analysis::_stdlib_stubs::lookup_stdlib_module(module).is_some() { return true; }
        return probe_stdlib_submodule(module);
    }
    let from_dir = real_file_path(from_file).and_then(|p| p.parent().map(Path::to_path_buf));
    if let Some(ref d) = from_dir { if has_py_module(d, &parts) { return true; } }
    for sp in search_paths { if has_py_module(sp, &parts) { return true; } }
    for extra in collect_extra_search_roots(from_dir.as_deref()) { if has_py_module(&extra, &parts) { return true; } }
    false
}

/// Compute package nesting depth of an imported `.typy` module (`#206`).
pub(super) fn child_pkg_depth(parent_depth: Option<usize>, module: &str, level: usize, resolved: &Path) -> usize
{
    let is_init = resolved.file_name().is_some_and(|n| n == "__init__.typy");
    let mod_parts = module.split('.').filter(|s| !s.is_empty()).count();
    let add = if is_init { mod_parts } else { mod_parts.saturating_sub(1) };
    if level == 0 { add } else { parent_depth.unwrap_or(level).saturating_sub(level.saturating_sub(1)) + add }
}

/// Wrap a leaf `ModuleType` recursively across `parts[1..]` for multi-level `import a.b.c` (`#214`).
pub(super) fn wrap_dotted_module(bound: &str, full_name: &str, leaf: crate::types::typesys::ModuleType) -> crate::types::typesys::ModuleType
{
    let parts: Vec<&str> = full_name.split('.').collect();
    let mut cur = leaf;
    for part in parts.iter().skip(1).rev()
    {
        let next_name = if *parts.first().unwrap_or(&bound) == bound && parts.len() == 2 { bound.to_string() } else { (*part).to_string() };
        cur = crate::types::typesys::ModuleType { name: next_name, members: vec![((*part).to_string(), TType::Module(cur))], types: Vec::new(), private_names: std::collections::BTreeSet::new() };
    }
    cur.name = bound.to_string();
    cur
}

/// Return `true` when `from . import a` inside `pkg/__init__.typy` would resolve to itself (`#205`).
pub(super) fn is_self_init_target(loader: &crate::analysis::module_loader::ModuleLoader, module: &str, level: usize, filename: &str) -> bool
{
    if !module.is_empty() || level == 0 { return false; }
    let Some(target) = loader.resolve_path(module, level, Some(filename)) else { return false; };
    let Some(cur) = real_file_path(Some(filename)) else { return false; };
    let t_canon = std::fs::canonicalize(&target).unwrap_or(target);
    t_canon == cur
}

/// Cached `site-packages` / `purelib` / `platlib` directories of the active Python interpreter (`#139`).
pub(super) fn interpreter_site_roots() -> &'static [PathBuf]
{
    static CACHE: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    CACHE.get_or_init(||
    {
        let Some(py) = crate::util::python_cmd::find_python_command() else { return Vec::new(); };
        let script = "import site, sysconfig; ps = list(site.getsitepackages()) + [site.getusersitepackages(), sysconfig.get_path('purelib') or '', sysconfig.get_path('platlib') or '']; print('\\n'.join(dict.fromkeys(p for p in ps if p)))";
        let Ok(out) = std::process::Command::new(&py.program).args(&py.prefix_args).arg("-c").arg(script).output() else { return Vec::new(); };
        if !out.status.success() { return Vec::new(); }
        String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| p.is_dir()).collect()
    }).as_slice()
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
        TType::TypeRef(n) => n != "object",
        TType::GenericRef(b) => b.1.iter().any(contains_type_ref),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e) | TType::Iterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => contains_type_ref(e),
        TType::Dict(k, v) => contains_type_ref(k) || contains_type_ref(v),
        TType::Mapping(kv) => contains_type_ref(&kv.0) || contains_type_ref(&kv.1),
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

/// Merge two `ModuleType` namespaces for repeated root imports such as `import os.path; import os` (`#175`).
pub(super) fn merge_module_types(a: &crate::types::typesys::ModuleType, b: &crate::types::typesys::ModuleType) -> crate::types::typesys::ModuleType
{
    let mut members = a.members.clone();
    for (k, v) in &b.members
    {
        if let Some((_, existing)) = members.iter_mut().find(|(ek, _)| ek == k)
        {
            if let (TType::Module(m1), TType::Module(m2)) = (&*existing, v) { *existing = TType::Module(merge_module_types(m1, m2)); }
        }
        else { members.push((k.clone(), v.clone())); }
    }
    let mut types = a.types.clone();
    for (k, v) in &b.types { if !types.iter().any(|(ek, _)| ek == k) { types.push((k.clone(), v.clone())); } }
    let mut private_names = a.private_names.clone();
    private_names.extend(b.private_names.iter().cloned());
    crate::types::typesys::ModuleType { name: a.name.clone(), members, types, private_names }
}

/// Resolve `mod.TypeName` dotted type references against `ModuleType` in `type_env`.
pub(super) fn resolve_module_type_impl(
    name: &str, args: &[crate::syntax::ast::TypeNode], span: crate::syntax::token::Span, type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>, filename: &str, type_params: &std::collections::BTreeSet<String>,
) -> Option<TType>
{
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() < 2 { return None; }
    let mut cur = type_env.get(parts[0])?.clone();
    if !matches!(cur, TType::Module(_)) { return None; }
    for part in &parts[1..]
    {
        let TType::Module(m) = &cur else { return None; };
        if m.private_names.contains(*part) { diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY211", format!("Type '{part}' is private to module '{}'", m.name))); return Some(TType::Unknown); }
        let Some((_, next_t)) = m.types.iter().find(|(k, _)| k == part) else { diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY102", format!("Module '{}' has no exported type '{part}'", m.name))); return Some(TType::Unknown); };
        cur = next_t.clone();
    }
    if matches!(cur, TType::Module(_)) { diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY102", format!("'{name}' is a module, not a type"))); return Some(TType::Unknown); }
    if matches!(cur, TType::TypeRef(_)) || args.is_empty() { return Some(cur); }
    let r_args: Vec<TType> = args.iter().map(|a| crate::analysis::type_resolve::resolve_type_node(a, type_env, diagnostics, filename, type_params, None)).collect();
    Some(crate::analysis::type_subst::instantiate_generic(&cur, &r_args, diagnostics, filename, name, span))
}
