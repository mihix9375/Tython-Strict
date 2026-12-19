//! Filesystem collection, temp directory guard, and Python runner helpers.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::analysis::module_loader::ModuleLoader;
use crate::codegen::emit_python;

/// RAII guard that removes its temporary directory on drop.
pub(super) struct TempDirGuard(pub(super) PathBuf);

impl TempDirGuard
{
    pub(super) fn new() -> io::Result<Self>
    {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = env::temp_dir().join(format!("tython_run_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempDirGuard
{
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Resolve input paths into deduplicated `(file_path, optional_root_dir)` pairs.
pub(super) fn collect_typy_files(raw_paths: &[String]) -> Option<Vec<(PathBuf, Option<PathBuf>)>>
{
    let mut collected = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for raw in raw_paths
    {
        let p = PathBuf::from(raw);
        if !p.exists() { eprintln!("error: path not found: {raw}"); return None; }
        if p.is_file()
        {
            let resolved = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(resolved) { collected.push((p, None)); }
        }
        else if p.is_dir()
        {
            let mut found = Vec::new();
            if let Err(err) = collect_dir_typy(&p, &mut found)
            {
                eprintln!("error: failed to read directory {raw}: {err}");
                return None;
            }
            found.sort();
            for m in found
            {
                let resolved = fs::canonicalize(&m).unwrap_or_else(|_| m.clone());
                if seen.insert(resolved) { collected.push((m, Some(p.clone()))); }
            }
        }
        else { eprintln!("error: unsupported path: {raw}"); return None; }
    }
    if collected.is_empty() { eprintln!("error: no .typy files found"); return None; }
    Some(collected)
}

fn collect_dir_typy(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()>
{
    for entry in fs::read_dir(dir)?
    {
        let path = entry?.path();
        if path.is_dir() { collect_dir_typy(&path, out)?; }
        else if path.is_file() && path.extension().is_some_and(|e| e == "typy") { out.push(path); }
    }
    Ok(())
}

/// Emit all resolved local `.typy` dependencies into matching relative paths under `tmp_dir`.
pub(super) fn emit_run_deps(loader: &ModuleLoader, main_resolved: &Path, tmp_dir: &Path) -> io::Result<()>
{
    let mut roots: Vec<&Path> = Vec::new();
    if let Some(parent) = main_resolved.parent() { roots.push(parent); }
    for sp in &loader.search_paths { roots.push(sp.as_path()); }

    for (dep_path, dep_res) in &loader.checked_results
    {
        if dep_path == main_resolved { continue; }
        let rel = roots
            .iter()
            .find_map(|r| dep_path.strip_prefix(r).ok().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from(dep_path.file_name().unwrap_or_default()));
        let dest = tmp_dir.join(rel).with_extension("py");
        if let Some(parent) = dest.parent() { fs::create_dir_all(parent)?; }
        fs::write(&dest, emit_python(dep_res, true))?;
    }
    Ok(())
}

/// Discovered Python 3 interpreter command and prefix arguments.
pub(crate) struct PythonCmd
{
    pub(crate) program: String,
    pub(crate) prefix_args: Vec<String>,
}

fn try_python(program: &str, prefix_args: &[&str]) -> Option<PythonCmd>
{
    let out = Command::new(program).args(prefix_args).arg("--version").output().ok()?;
    if !out.status.success() { return None; }
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !text.contains("Python ") { return None; }
    Some(PythonCmd
    {
        program: program.to_string(),
        prefix_args: prefix_args.iter().map(|s| (*s).to_string()).collect(),
    })
}

fn venv_python(root: &Path) -> Option<PythonCmd>
{
    let candidates = if cfg!(windows)
    {
        [root.join("Scripts").join("python.exe"), root.join("bin").join("python")]
    }
    else
    {
        [root.join("bin").join("python"), root.join("Scripts").join("python.exe")]
    };
    candidates.into_iter().filter(|p| p.is_file()).find_map(|p| try_python(&p.to_string_lossy(), &[]))
}

/// Locate a working Python 3 interpreter across env vars, venvs, and PATH.
pub(crate) fn find_python_command() -> Option<PythonCmd>
{
    if let Ok(c) = env::var("TYTHON_PYTHON")
    {
        if !c.is_empty() { if let Some(cmd) = try_python(&c, &[]) { return Some(cmd); } }
    }
    if let Ok(v) = env::var("VIRTUAL_ENV") { if let Some(cmd) = venv_python(Path::new(&v)) { return Some(cmd); } }
    if let Ok(cwd) = env::current_dir() { if let Some(cmd) = venv_python(&cwd.join(".venv")) { return Some(cmd); } }
    for cand in ["python3", "python"] { if let Some(cmd) = try_python(cand, &[]) { return Some(cmd); } }
    if cfg!(windows) { return try_python("py", &["-3"]); }
    None
}

/// Prepend `src_parent` (without Windows `\\?\` prefix) to `PYTHONPATH`.
pub(super) fn build_pythonpath(src_parent: Option<&Path>) -> OsString
{
    let Some(parent) = src_parent else { return env::var_os("PYTHONPATH").unwrap_or_default(); };
    let clean = match parent.to_str()
    {
        Some(s) if s.starts_with(r"\\?\UNC\") => PathBuf::from(format!(r"\\{}", &s[8..])),
        Some(s) if s.starts_with(r"\\?\") => PathBuf::from(&s[4..]),
        _ => parent.to_path_buf(),
    };
    let mut paths = vec![clean];
    if let Some(existing) = env::var_os("PYTHONPATH") { paths.extend(env::split_paths(&existing)); }
    env::join_paths(paths).unwrap_or_else(|_| parent.as_os_str().to_os_string())
}
