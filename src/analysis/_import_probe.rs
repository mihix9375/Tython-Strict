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

/// Cached `site-packages` / `purelib` / `platlib` directories of the active Python interpreter (`#139`).
pub(super) fn interpreter_site_roots() -> &'static [PathBuf]
{
    static CACHE: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    CACHE.get_or_init(||
    {
        let Some(py) = crate::cli::_fs_run::find_python_command() else { return Vec::new(); };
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
        TType::TypeRef(_) => true,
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
