//! Synthetic package layout runner for relative imports in `tython run` (`#119`).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::analysis::checker::CheckResult;
use crate::analysis::module_loader::ModuleLoader;
use crate::codegen::emit_python;
use crate::syntax::ast::{ModuleNode, Stmt, StmtKind};

fn stmts_have_rel_import(stmts: &[Stmt]) -> bool
{
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::ImportFrom { level, .. } if *level > 0 => true,
        StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
            stmts_have_rel_import(body) || stmts_have_rel_import(orelse),
        StmtKind::Try { body, handlers, orelse, finalbody } =>
            stmts_have_rel_import(body) || stmts_have_rel_import(orelse) || stmts_have_rel_import(finalbody)
            || handlers.iter().any(|h| stmts_have_rel_import(&h.body)),
        StmtKind::With { body, .. } | StmtKind::FuncDef { body, .. } | StmtKind::ClassDef { body, .. } =>
            stmts_have_rel_import(body),
        StmtKind::Match { cases, .. } => cases.iter().any(|c| stmts_have_rel_import(&c.body)),
        _ => false,
    })
}

fn max_rel_level(stmts: &[Stmt]) -> usize
{
    let mut best = 0;
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::ImportFrom { level, .. } => best = best.max(*level),
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                best = best.max(max_rel_level(body)).max(max_rel_level(orelse)),
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                best = best.max(max_rel_level(body)).max(max_rel_level(orelse)).max(max_rel_level(finalbody));
                for h in handlers { best = best.max(max_rel_level(&h.body)); }
            }
            StmtKind::With { body, .. } | StmtKind::FuncDef { body, .. } | StmtKind::ClassDef { body, .. } =>
                best = best.max(max_rel_level(body)),
            StmtKind::Match { cases, .. } => for c in cases { best = best.max(max_rel_level(&c.body)); },
            _ => {}
        }
    }
    best
}

pub(super) fn uses_relative_imports(main_mod: &ModuleNode, _loader: &ModuleLoader) -> bool
{
    stmts_have_rel_import(&main_mod.body)
}

/// Emit `main` and all checked `.typy` deps into a synthetic package `_tython_pkg` and return `(mod_name, main_emitted_dir)`.
pub(super) fn emit_as_package(
    main_res: &CheckResult,
    loader: &ModuleLoader,
    main_resolved: &Path,
    tmp_dir: &Path,
) -> io::Result<(String, PathBuf)>
{
    let mut need_up = max_rel_level(&main_res.module.body).saturating_sub(1);
    let main_dir = main_resolved.parent().unwrap_or_else(|| Path::new("."));
    let mut all_paths: Vec<PathBuf> = vec![main_resolved.to_path_buf()];
    all_paths.extend(loader.checked_results.keys().cloned());
    let mut root = main_dir.to_path_buf();
    for _ in 0..need_up { if let Some(p) = root.parent() { root = p.to_path_buf(); } }
    for p in &all_paths
    {
        while !p.starts_with(&root)
        {
            if let Some(par) = root.parent() { root = par.to_path_buf(); } else { break; }
        }
    }
    let _ = &mut need_up;
    let pkg_root = tmp_dir.join("_tython_pkg");
    let mut pkg_dirs: HashSet<PathBuf> = HashSet::new();
    pkg_dirs.insert(PathBuf::new());

    let write_entry = |src_p: &Path, code: String, dirs: &mut HashSet<PathBuf>| -> io::Result<PathBuf>
    {
        let rel = src_p.strip_prefix(&root).unwrap_or_else(|_| Path::new(src_p.file_name().unwrap_or_default())).with_extension("py");
        let dest = pkg_root.join(&rel);
        if let Some(par) = dest.parent()
        {
            fs::create_dir_all(par)?;
            let mut cur = rel.parent();
            while let Some(d) = cur
            {
                if d.as_os_str().is_empty() { break; }
                dirs.insert(d.to_path_buf());
                cur = d.parent();
            }
        }
        fs::write(&dest, code)?;
        Ok(rel)
    };

    let main_rel = write_entry(main_resolved, emit_python(main_res, true), &mut pkg_dirs)?;
    for (dep_p, dep_res) in &loader.checked_results
    {
        if dep_p != main_resolved { let _ = write_entry(dep_p, emit_python(dep_res, true), &mut pkg_dirs)?; }
    }
    for rel_dir in pkg_dirs
    {
        let init_p = pkg_root.join(&rel_dir).join("__init__.py");
        if init_p.exists() { continue; }
        let real_dir = root.join(&rel_dir);
        let init_src = format!("__path__.append({:?})\n", real_dir.to_string_lossy());
        fs::create_dir_all(init_p.parent().unwrap_or(&pkg_root))?;
        fs::write(init_p, init_src)?;
    }
    let main_emitted_dir = pkg_root.join(main_rel.parent().unwrap_or_else(|| Path::new("")));
    let mut mod_parts: Vec<String> = vec!["_tython_pkg".to_string()];
    for comp in main_rel.with_extension("").components()
    {
        mod_parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    Ok((mod_parts.join("."), main_emitted_dir))
}
