//! Filesystem path resolution, site-packages probing, and fallback binding helpers.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::analysis::binder::bind_module;
use crate::analysis::modules::loader::{ModuleExports, ModuleKind, ModuleLoader};
use crate::analysis::scope::Symbol;
use crate::syntax::parse_source;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{make_union, FuncType, ParamType, TType};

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
    [with_suffix(base, ".typy"), base.join("__init__.typy"), with_suffix(base, ".pyi"), base.join("__init__.pyi")]
        .into_iter().find(|c| c.is_file())
}

fn venv_site_packages(venv: &Path, out: &mut Vec<PathBuf>)
{
    let win = venv.join("Lib").join("site-packages");
    if win.is_dir() { out.push(win); }
    let lib = venv.join("lib");
    if let Ok(entries) = std::fs::read_dir(lib)
    {
        for entry in entries.flatten()
        {
            if entry.file_name().to_string_lossy().starts_with("python")
            {
                let sp = entry.path().join("site-packages");
                if sp.is_dir() { out.push(sp); }
            }
        }
    }
}

/// Probe `PYTHONPATH`, `VIRTUAL_ENV`, and local `.venv` `site-packages` directories.
pub(crate) fn collect_extra_search_roots(from_dir: Option<&Path>) -> Vec<PathBuf>
{
    let mut roots = Vec::new();
    if let Some(pp) = std::env::var_os("PYTHONPATH") { for p in std::env::split_paths(&pp) { if p.is_dir() { roots.push(p); } } }
    if let Some(venv) = std::env::var_os("VIRTUAL_ENV") { venv_site_packages(&PathBuf::from(venv), &mut roots); }
    let cwd = std::env::current_dir().ok();
    for start in [from_dir, cwd.as_deref()].into_iter().flatten()
    {
        let mut cur = Some(start);
        while let Some(dir) = cur
        {
            let v = dir.join(".venv");
            if v.is_dir() { venv_site_packages(&v, &mut roots); break; }
            cur = dir.parent();
        }
    }
    for p in crate::analysis::modules::untyped_probe::interpreter_site_roots() { if !roots.contains(p) { roots.push(p.clone()); } }
    roots
}

/// Locate a `.pyi`, `-stubs`, or `py.typed` `.py` file under a `site-packages`/`PYTHONPATH` root.
pub(super) fn find_site_pkg_file(root: &Path, parts: &[&str]) -> Option<PathBuf>
{
    if parts.is_empty() { return None; }
    let mut base = root.to_path_buf();
    for part in parts { base.push(part); }
    if let Some(found) = find_module_file(&base) { return Some(found); }
    let mut stub_base = root.join(format!("{}-stubs", parts[0]));
    for part in &parts[1..] { stub_base.push(part); }
    if let Some(found) = [with_suffix(&stub_base, ".pyi"), stub_base.join("__init__.pyi")].into_iter().find(|c| c.is_file()) { return Some(found); }
    if root.join(parts[0]).join("py.typed").is_file()
    {
        return [with_suffix(&base, ".py"), base.join("__init__.py")].into_iter().find(|c| c.is_file());
    }
    None
}

fn resolve_deep_ref(ty: &TType, type_env: &TypeEnv, seen: &mut BTreeSet<String>) -> TType
{
    match ty
    {
        TType::TypeRef(name) =>
        {
            if !seen.insert(name.clone()) { return ty.clone(); }
            let out = type_env.get(name).map_or_else(|| ty.clone(), |t| resolve_deep_ref(t, type_env, seen));
            seen.remove(name);
            out
        }
        TType::GenericRef(b) => TType::GenericRef(Box::new((b.0.clone(), b.1.iter().map(|a| resolve_deep_ref(a, type_env, seen)).collect()))),
        TType::List(e) => TType::List(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Set(e) => TType::Set(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Sequence(e) => TType::Sequence(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Dict(k, v) => TType::Dict(Box::new(resolve_deep_ref(k, type_env, seen)), Box::new(resolve_deep_ref(v, type_env, seen))),
        TType::Mapping(kv) => TType::Mapping(Box::new((resolve_deep_ref(&kv.0, type_env, seen), resolve_deep_ref(&kv.1, type_env, seen)))),
        TType::Iterable(e) => TType::Iterable(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Iterator(e) => TType::Iterator(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::AsyncIterable(e) => TType::AsyncIterable(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::AsyncIterator(e) => TType::AsyncIterator(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Generator(g) => TType::Generator(Box::new((resolve_deep_ref(&g.0, type_env, seen), resolve_deep_ref(&g.1, type_env, seen), resolve_deep_ref(&g.2, type_env, seen)))),
        TType::AsyncGenerator(g) => TType::AsyncGenerator(Box::new((resolve_deep_ref(&g.0, type_env, seen), resolve_deep_ref(&g.1, type_env, seen)))),
        TType::DictView(e) => TType::DictView(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Awaitable(e) => TType::Awaitable(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Type(e) => TType::Type(Box::new(resolve_deep_ref(e, type_env, seen))),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| resolve_deep_ref(e, type_env, seen)).collect(), variadic: *variadic },
        TType::Union(ms) => make_union(ms.iter().map(|m| resolve_deep_ref(m, type_env, seen)).collect()),
        _ => ty.clone(),
    }
}

pub(crate) fn resolve_func_refs(fn_t: &FuncType, type_env: &TypeEnv) -> FuncType
{
    let params = fn_t.params.iter().map(|p| ParamType::with_kind(p.name.clone(), resolve_deep_ref(&p.ty, type_env, &mut BTreeSet::new()), p.has_default, p.kind)).collect();
    let ret = resolve_deep_ref(&fn_t.ret, type_env, &mut BTreeSet::new());
    FuncType { params, ret: Box::new(ret), type_params: fn_t.type_params.clone(), is_async: fn_t.is_async, any_params: fn_t.any_params, is_lru_wrapped: fn_t.is_lru_wrapped, orderable_tps: fn_t.orderable_tps.clone(), overloads: fn_t.overloads.iter().map(|o| resolve_func_refs(o, type_env)).collect(), param_spec: fn_t.param_spec.clone(), tp_bounds: fn_t.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| resolve_deep_ref(b, type_env, &mut BTreeSet::new())).collect(), *c)).collect() }
}

pub(super) fn bind_typy_fallback(loader: &mut ModuleLoader, src: &str, filename: &str, resolved: &Path, mod_name: String) -> ModuleExports
{
    let module = match parse_source(src, filename)
    {
        Ok(m) => m,
        Err(diags) => return ModuleExports { name: mod_name, symbols: HashMap::new(), type_env: HashMap::new(), private_names: BTreeSet::new(), source_path: resolved.to_path_buf(), kind: ModuleKind::Typy, diagnostics: diags },
    };
    let mut bound = bind_module(&module, filename, loader, None);
    let mut symbols = HashMap::new();
    if let Some(root_syms) = bound.scopes.symbols(bound.root_scope)
    {
        for (k, s) in root_syms
        {
            let ty = match &s.ty { TType::Func(fn_t) => TType::Func(resolve_func_refs(fn_t, &bound.type_env)), other => other.clone() };
            symbols.insert(k.clone(), Symbol::new(&s.name, ty, s.kind, s.line, s.col, s.is_private));
        }
    }
    let mod_uid = real_file_path(Some(filename)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| filename.to_string());
    let mut sym_tys: Vec<&mut TType> = symbols.values_mut().map(|s| &mut s.ty).collect();
    crate::types::unfold::qualify_exports(&mut sym_tys, &mut bound.type_env, &mod_uid);
    ModuleExports { name: mod_name, symbols, type_env: bound.type_env, private_names: bound.private_names, source_path: resolved.to_path_buf(), kind: ModuleKind::Typy, diagnostics: bound.diagnostics }
}
