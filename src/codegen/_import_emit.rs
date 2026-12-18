//! Import statement formatting, ruff-compliant sorting, and `.pyi` unused-import filtering.

use std::collections::{BTreeMap, BTreeSet};

use crate::codegen::_stdlib::is_stdlib_module;
use crate::codegen::type_emit::TypeEmitContext;
use crate::syntax::ast::{Stmt, StmtKind};

/// Render an `Import` or `ImportFrom` statement as Python source.
pub fn format_import_stmt(stmt: &Stmt) -> String
{
    match &stmt.kind
    {
        StmtKind::Import { names } => format!("import {}", format_import_names(names)),
        StmtKind::ImportFrom { module, names, level } =>
        {
            format!("from {}{module} import {}", ".".repeat(*level), format_import_names(names))
        }
        _ => String::new(),
    }
}

fn format_import_names(names: &[(String, Option<String>)]) -> String
{
    names.iter().map(|(n, a)| match a
    {
        Some(alias) => format!("{n} as {alias}"),
        None => n.clone(),
    }).collect::<Vec<_>>().join(", ")
}

/// Split contiguous leading import statements from the rest of the module body.
pub fn split_leading_imports(body: &[Stmt]) -> (&[Stmt], &[Stmt])
{
    let idx = body
        .iter()
        .position(|s| !matches!(&s.kind, StmtKind::Import { .. } | StmtKind::ImportFrom { .. }))
        .unwrap_or(body.len());
    (&body[..idx], &body[idx..])
}

fn format_from_line(mod_name: &str, names: &[String]) -> Vec<String>
{
    let line = format!("from {mod_name} import {}", names.join(", "));
    if line.len() <= 100 { return vec![line]; }
    let mut out = vec![format!("from {mod_name} import (")];
    for n in names { out.push(format!("    {n},")); }
    out.push(")".into());
    out
}

/// Assemble sorted, ruff-compliant stdlib, third-party, and local import groups.
pub fn assemble_import_header(
    ctx: &TypeEmitContext<'_>,
    user_imports: &[Stmt],
    include_runtime_import: bool,
) -> Vec<String>
{
    let mut std_plain: BTreeSet<String> = BTreeSet::new();
    let mut std_from: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut std_from_raw: Vec<(String, String)> = Vec::new();
    let mut other_plain: BTreeSet<String> = BTreeSet::new();
    let mut other_from: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut other_from_raw: Vec<(String, String)> = Vec::new();
    let mut local_from: Vec<(usize, String, String)> = Vec::new();

    if !ctx.needed_abc.is_empty()
    {
        std_from.entry("collections.abc".into()).or_default().extend(ctx.needed_abc.iter().cloned());
    }
    if ctx.needed_dataclasses
    {
        std_from.entry("dataclasses".into()).or_default().insert("dataclass".into());
    }
    if !ctx.needed_typing.is_empty()
    {
        std_from.entry("typing".into()).or_default().extend(ctx.needed_typing.iter().cloned());
    }
    if include_runtime_import
    {
        local_from.push((0, "tython_runtime".into(), "from tython_runtime import _tython_check".into()));
    }
    for imp in user_imports
    {
        match &imp.kind
        {
            StmtKind::Import { names } =>
            {
                for (name, asname) in names
                {
                    let root = name.split('.').next().unwrap_or(name);
                    let line = match asname
                    {
                        Some(a) => format!("import {name} as {a}"),
                        None => format!("import {name}"),
                    };
                    if is_stdlib_module(root) { std_plain.insert(line); } else { other_plain.insert(line); }
                }
            }
            StmtKind::ImportFrom { module, names, level } =>
            {
                let root = module.split('.').next().unwrap_or(module);
                if *level > 0 || root == "tython"
                {
                    local_from.push((*level, module.clone(), format_import_stmt(imp)));
                }
                else if is_stdlib_module(root) && names.iter().all(|(_, a)| a.is_none())
                {
                    std_from.entry(module.clone()).or_default().extend(names.iter().map(|(n, _)| n.clone()));
                }
                else if is_stdlib_module(root)
                {
                    std_from_raw.push((module.clone(), format_import_stmt(imp)));
                }
                else if names.iter().all(|(_, a)| a.is_none())
                {
                    other_from.entry(module.clone()).or_default().extend(names.iter().map(|(n, _)| n.clone()));
                }
                else { other_from_raw.push((module.clone(), format_import_stmt(imp))); }
            }
            _ => {}
        }
    }
    build_import_groups(std_plain, std_from, std_from_raw, other_plain, other_from, other_from_raw, local_from)
}

fn build_import_groups(
    std_plain: BTreeSet<String>,
    std_from: BTreeMap<String, BTreeSet<String>>,
    mut std_from_raw: Vec<(String, String)>,
    other_plain: BTreeSet<String>,
    other_from: BTreeMap<String, BTreeSet<String>>,
    mut other_from_raw: Vec<(String, String)>,
    mut local_from: Vec<(usize, String, String)>,
) -> Vec<String>
{
    std_from_raw.sort();
    other_from_raw.sort();
    local_from.sort();
    let mut std_lines: Vec<String> = std_plain.into_iter().collect();
    for (mod_name, names) in std_from
    {
        let sorted_names: Vec<String> = names.into_iter().collect();
        std_lines.extend(format_from_line(&mod_name, &sorted_names));
    }
    std_lines.extend(std_from_raw.into_iter().map(|(_, line)| line));
    let mut other_lines: Vec<String> = other_plain.into_iter().collect();
    for (mod_name, names) in other_from
    {
        let sorted_names: Vec<String> = names.into_iter().collect();
        other_lines.extend(format_from_line(&mod_name, &sorted_names));
    }
    other_lines.extend(other_from_raw.into_iter().map(|(_, line)| line));
    let local_lines: Vec<String> = local_from.into_iter().map(|(_, _, line)| line).collect();

    let groups: Vec<Vec<String>> = [std_lines, other_lines, local_lines]
        .into_iter().filter(|g| !g.is_empty()).collect();
    let mut out = Vec::new();
    for (idx, grp) in groups.into_iter().enumerate()
    {
        if idx > 0 { out.push(String::new()); }
        out.extend(grp);
    }
    out
}
