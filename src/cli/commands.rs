//! Command handler implementations for `check`, `build`, `run`, and `lsp`.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::analysis::checker::{check_source_with_loader, CheckResult};
use crate::analysis::module_loader::ModuleLoader;
use crate::codegen::emit_python;
use crate::diagnostics::{DiagFormat, Diagnostic, Severity, SourceCache};

use crate::util::python_cmd::find_python_command;

use super::_build_plan::plan_build;
use super::_fs_run::{build_pythonpath, collect_typy_files, emit_run_deps, TempDirGuard};
use super::_run_pkg::{emit_as_package, uses_relative_imports};

fn print_diag(diag: &Diagnostic, format: DiagFormat, cache: &mut SourceCache)
{
    match format
    {
        DiagFormat::Pretty => eprintln!("{}\n", diag.format_pretty(cache.get(&diag.file))),
        DiagFormat::Short => eprintln!("{}", diag.format_short()),
    }
}

/// Type-check all files with a shared `ModuleLoader` and print deduplicated errors in `Pretty` format.
pub fn check_all(files: &[(PathBuf, Option<PathBuf>)]) -> Option<Vec<(PathBuf, Option<PathBuf>, CheckResult)>>
{
    check_all_with_format(files, DiagFormat::Pretty)
}

/// Type-check all files with a shared `ModuleLoader` and print deduplicated errors using `format`.
pub fn check_all_with_format(files: &[(PathBuf, Option<PathBuf>)], format: DiagFormat) -> Option<Vec<(PathBuf, Option<PathBuf>, CheckResult)>>
{
    let mut loader = ModuleLoader::default();
    let mut results = Vec::new();
    let mut seen_diags: HashSet<Diagnostic> = HashSet::new();
    let mut cache = SourceCache::default();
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
            let key = src_path.to_string_lossy().into_owned();
            cache.preload(key.clone(), src.clone());
            check_source_with_loader(&src, &key, &mut loader)
        };
        if !res.diagnostics.is_empty()
        {
            for diag in &res.diagnostics
            {
                if diag.severity == Severity::Error { has_errors = true; }
                if seen_diags.insert(diag.clone()) { print_diag(diag, format, &mut cache); }
            }
        }
        results.push((src_path.clone(), root_dir.clone(), res));
    }
    if has_errors { None } else { Some(results) }
}

/// Execute `tython check [--format ...] <paths...>`.
pub fn cmd_check(paths: &[String], format: DiagFormat) -> i32
{
    let Some(files) = collect_typy_files(paths) else { return 1; };
    let Some(checked) = check_all_with_format(&files, format) else { return 1; };
    println!("Checked {} file(s): 0 errors", checked.len());
    0
}

/// Execute `tython build [--format ...] <paths...>`.
pub fn cmd_build(
    paths: &[String],
    out_dir: Option<&str>,
    emit_stub: bool,
    standalone_runtime: bool,
    force: bool,
    format: DiagFormat,
) -> i32
{
    let Some(files) = collect_typy_files(paths) else { return 1; };
    let Some(checked) = check_all_with_format(&files, format) else { return 1; };
    let out_root = out_dir.map(PathBuf::from);
    let Ok(plan) = plan_build(&checked, out_root.as_deref(), emit_stub, standalone_runtime, force)
    else { return 1; };

    for (dest, content) in &plan.writes
    {
        if let Some(parent) = dest.parent()
        {
            if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err()
            {
                eprintln!("error: failed to create directory {}", parent.display());
                return 1;
            }
        }
        if let Err(err) = fs::write(dest, content)
        {
            eprintln!("error: failed to write {}: {err}", dest.display());
            return 1;
        }
    }
    println!("Built {} file(s)", plan.count);
    0
}

/// Execute `tython run [--format ...] <file.typy> [-- <args...>]`.
pub fn cmd_run(file_arg: &str, trailing: &[String], format: DiagFormat) -> i32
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
        let mut cache = SourceCache::default();
        cache.preload(file_arg, src);
        let mut has_err = false;
        for diag in &res.diagnostics
        {
            if diag.severity == Severity::Error { has_err = true; }
            print_diag(diag, format, &mut cache);
        }
        if has_err { return 1; }
    }

    let args = if trailing.first().is_some_and(|a| a == "--") { &trailing[1..] } else { trailing };
    let main_resolved = fs::canonicalize(&src_path).unwrap_or_else(|_| src_path.clone());
    let Ok(tmp_guard) = TempDirGuard::new() else
    {
        eprintln!("error: failed to create temporary directory");
        return 1;
    };
    let Some(py_cmd) = find_python_command() else
    {
        eprintln!("error: Python 3 interpreter not found");
        return 1;
    };
    let use_pkg = uses_relative_imports(&res.module, &loader);
    let mut cmd = Command::new(&py_cmd.program);
    cmd.args(&py_cmd.prefix_args);
    if use_pkg
    {
        let Ok((mod_name, main_emitted_dir)) = emit_as_package(&res, &loader, &main_resolved, &tmp_guard.0) else
        {
            eprintln!("error: failed to emit synthetic package");
            return 1;
        };
        let mut pp = vec![tmp_guard.0.clone(), main_emitted_dir];
        if let Some(p) = main_resolved.parent() { pp.push(p.to_path_buf()); }
        if let Some(existing) = std::env::var_os("PYTHONPATH") { pp.extend(std::env::split_paths(&existing)); }
        cmd.arg("-m").arg(mod_name).args(args).env("PYTHONPATH", std::env::join_paths(pp).unwrap_or_default());
    }
    else
    {
        if let Err(err) = emit_run_deps(&loader, &main_resolved, &tmp_guard.0)
        {
            eprintln!("error: failed to emit module dependencies: {err}");
            return 1;
        }
        let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("main");
        let tmp_py = tmp_guard.0.join(format!("{stem}.py"));
        if let Err(err) = fs::write(&tmp_py, emit_python(&res, true))
        {
            eprintln!("error: failed to write temporary script: {err}");
            return 1;
        }
        cmd.arg(&tmp_py).args(args).env("PYTHONPATH", build_pythonpath(main_resolved.parent()));
    }
    match cmd.status()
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
