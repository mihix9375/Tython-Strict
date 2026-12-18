//! Command handler implementations for `check`, `build`, `run`, and `lsp`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::analysis::checker::{check_source_with_loader, CheckResult};
use crate::analysis::module_loader::ModuleLoader;
use crate::codegen::{emit_pyi, emit_python, get_standalone_runtime_source};
use crate::diagnostics::Diagnostic;

use super::_fs_run::{build_pythonpath, collect_typy_files, emit_run_deps, find_python_command, TempDirGuard};

/// Type-check all files with a shared `ModuleLoader` and print deduplicated errors to stderr.
pub fn check_all(files: &[(PathBuf, Option<PathBuf>)]) -> Option<Vec<(PathBuf, Option<PathBuf>, CheckResult)>>
{
    let mut loader = ModuleLoader::default();
    let mut results = Vec::new();
    let mut seen_diags: HashSet<Diagnostic> = HashSet::new();
    let mut has_errors = false;

    for (src_path, root_dir) in files
    {
        let resolved = fs::canonicalize(src_path).unwrap_or_else(|_| src_path.clone());
        let res = if let Some(cached) = loader.checked_results.get(&resolved)
        {
            cached.clone()
        }
        else
        {
            let Ok(src) = fs::read_to_string(src_path) else
            {
                eprintln!("error: failed to read {}", src_path.display());
                return None;
            };
            check_source_with_loader(&src, &src_path.to_string_lossy(), &mut loader)
        };
        if !res.diagnostics.is_empty()
        {
            has_errors = true;
            for diag in &res.diagnostics
            {
                if seen_diags.insert(diag.clone()) { eprintln!("{}", diag.format()); }
            }
        }
        results.push((src_path.clone(), root_dir.clone(), res));
    }
    if has_errors { None } else { Some(results) }
}

/// Execute `tython check <paths...>`.
pub fn cmd_check(paths: &[String]) -> i32
{
    let Some(files) = collect_typy_files(paths) else { return 1; };
    let Some(checked) = check_all(&files) else { return 1; };
    println!("Checked {} file(s): 0 errors", checked.len());
    0
}

/// Execute `tython build <paths...>`.
pub fn cmd_build(paths: &[String], out_dir: Option<&str>, emit_stub: bool, standalone_runtime: bool) -> i32
{
    let Some(files) = collect_typy_files(paths) else { return 1; };
    let Some(checked) = check_all(&files) else { return 1; };
    let out_root = out_dir.map(PathBuf::from);
    let mut wrote_shared_rt = false;

    for (src_path, root_dir, res) in &checked
    {
        let dest_base = match &out_root
        {
            Some(out_r) =>
            {
                let rel = match root_dir
                {
                    Some(r) => src_path.strip_prefix(r).unwrap_or(src_path.as_path()).to_path_buf(),
                    None => PathBuf::from(src_path.file_name().unwrap_or_default()),
                };
                out_r.join(rel)
            }
            None => src_path.clone(),
        };
        let py_path = dest_base.with_extension("py");
        if let Some(parent) = py_path.parent()
        {
            if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err()
            {
                eprintln!("error: failed to create directory {}", parent.display());
                return 1;
            }
        }
        let py_code = emit_python(res, standalone_runtime);
        if !standalone_runtime && !wrote_shared_rt && py_code.contains("from tython_runtime import _tython_check")
        {
            let rt_dir = out_root.as_deref().or_else(|| py_path.parent()).unwrap_or_else(|| Path::new("."));
            let rt_path = rt_dir.join("tython_runtime.py");
            if let Err(err) = fs::write(&rt_path, get_standalone_runtime_source())
            {
                eprintln!("error: failed to write {}: {err}", rt_path.display());
                return 1;
            }
            wrote_shared_rt = true;
        }
        if let Err(err) = fs::write(&py_path, py_code)
        {
            eprintln!("error: failed to write {}: {err}", py_path.display());
            return 1;
        }
        if emit_stub
        {
            let pyi_path = dest_base.with_extension("pyi");
            if let Err(err) = fs::write(&pyi_path, emit_pyi(res))
            {
                eprintln!("error: failed to write {}: {err}", pyi_path.display());
                return 1;
            }
        }
    }
    println!("Built {} file(s)", checked.len());
    0
}

/// Execute `tython run <file.typy> [-- <args...>]`.
pub fn cmd_run(file_arg: &str, trailing: &[String]) -> i32
{
    let src_path = PathBuf::from(file_arg);
    if !src_path.is_file() { eprintln!("error: file not found: {file_arg}"); return 1; }
    let Ok(src) = fs::read_to_string(&src_path) else
    {
        eprintln!("error: failed to read {file_arg}");
        return 1;
    };
    let mut loader = ModuleLoader::default();
    let res = check_source_with_loader(&src, file_arg, &mut loader);
    if !res.diagnostics.is_empty()
    {
        for diag in &res.diagnostics { eprintln!("{}", diag.format()); }
        return 1;
    }

    let args = if trailing.first().is_some_and(|a| a == "--") { &trailing[1..] } else { trailing };
    let py_code = emit_python(&res, true);
    let main_resolved = fs::canonicalize(&src_path).unwrap_or_else(|_| src_path.clone());
    let Ok(tmp_guard) = TempDirGuard::new() else
    {
        eprintln!("error: failed to create temporary directory");
        return 1;
    };
    if let Err(err) = emit_run_deps(&loader, &main_resolved, &tmp_guard.0)
    {
        eprintln!("error: failed to emit module dependencies: {err}");
        return 1;
    }
    let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("main");
    let tmp_py = tmp_guard.0.join(format!("{stem}.py"));
    if let Err(err) = fs::write(&tmp_py, py_code)
    {
        eprintln!("error: failed to write temporary script: {err}");
        return 1;
    }
    let Some(py_cmd) = find_python_command() else
    {
        eprintln!("error: Python 3 interpreter not found");
        return 1;
    };
    let pythonpath = build_pythonpath(main_resolved.parent());
    match Command::new(&py_cmd.program)
        .args(&py_cmd.prefix_args)
        .arg(&tmp_py)
        .args(args)
        .env("PYTHONPATH", pythonpath)
        .status()
    {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => { eprintln!("error: failed to execute Python: {err}"); 1 }
    }
}

/// Execute `tython lsp [--stdio]`.
pub fn cmd_lsp() -> i32
{
    crate::lsp::serve_stdio()
}
