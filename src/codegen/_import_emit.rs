//! Import statement formatting, ruff-compliant sorting, and `__future__` header emission.

use std::collections::{BTreeMap, BTreeSet};

use crate::codegen::_import_filter::{format_from_line, join_import_groups, merge_import_group};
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

/// Assemble sorted, ruff-compliant future, stdlib, third-party, and local import groups.
pub fn assemble_import_header(
    ctx: &TypeEmitContext<'_>,
    user_imports: &[Stmt],
    include_runtime_import: bool,
    emit_future: bool,
) -> Vec<String>
{
    let mut future_names: BTreeSet<String> = BTreeSet::new();
    if emit_future { future_names.insert("annotations".into()); }
    let (mut std_plain, mut other_plain) = (BTreeSet::new(), BTreeSet::new());
    let mut std_from: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut other_from: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let (mut std_raw, mut other_raw) = (Vec::new(), Vec::new());
    let mut local_from: Vec<(usize, String, String)> = Vec::new();
    let mut user_typing: BTreeSet<String> = BTreeSet::new();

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
                if *level == 0 && module == "__future__"
                {
                    for (n, a) in names
                    {
                        if !emit_future && n == "annotations" { continue; }
                        let entry = a.as_ref().map_or_else(|| n.clone(), |al| format!("{n} as {al}"));
                        future_names.insert(entry);
                    }
                    continue;
                }
                if *level == 0 && module == "typing"
                {
                    for (n, a) in names { if a.is_none() { user_typing.insert(n.clone()); } }
                }
                if *level > 0 || root == "tython"
                {
                    local_from.push((*level, module.clone(), format_import_stmt(imp)));
                }
                else if is_stdlib_module(root)
                {
                    let (plain, aliased): (Vec<_>, Vec<_>) = names.iter().filter(|(n, _)| !(module == "typing" && n == "TypeIs")).partition(|(n, a)| n != "*" && a.is_none());
                    if !plain.is_empty() { std_from.entry(module.clone()).or_default().extend(plain.into_iter().map(|(n, _)| n.clone())); }
                    for (n, a) in aliased { std_raw.push((module.clone(), format!("from {module} import {}", format_import_names(&[(n.clone(), a.clone())])))); }
                }
                else
                {
                    let (plain, aliased): (Vec<_>, Vec<_>) = names.iter().partition(|(n, a)| n != "*" && a.is_none());
                    if !plain.is_empty() { other_from.entry(module.clone()).or_default().extend(plain.into_iter().map(|(n, _)| n.clone())); }
                    for (n, a) in aliased { other_raw.push((module.clone(), format!("from {module} import {}", format_import_names(&[(n.clone(), a.clone())])))); }
                }
            }
            _ => {}
        }
    }
    add_needed_imports(ctx, &user_typing, &mut std_from, &mut std_raw);
    let fut: Vec<String> = future_names.into_iter().collect();
    let future_lines = if fut.is_empty() { Vec::new() } else { format_from_line("__future__", &fut) };
    let std_lines = merge_import_group(std_plain, std_from, std_raw);
    let other_lines = merge_import_group(other_plain, other_from, other_raw);
    local_from.sort();
    let local_lines: Vec<String> = local_from.into_iter().map(|(_, _, l)| l).collect();
    join_import_groups([future_lines, std_lines, other_lines, local_lines])
}

fn add_needed_imports(
    ctx: &TypeEmitContext<'_>,
    user_typing: &BTreeSet<String>,
    std_from: &mut BTreeMap<String, BTreeSet<String>>,
    std_raw: &mut Vec<(String, String)>,
)
{
    for sym in &ctx.needed_abc
    {
        if ctx.collisions.contains(sym)
        {
            std_raw.push(("collections.abc".into(), format!("from collections.abc import {sym} as _tython_{sym}")));
        }
        else if !user_typing.contains(sym)
        {
            std_from.entry("collections.abc".into()).or_default().insert(sym.clone());
        }
    }
    if ctx.needed_dataclasses
    {
        if ctx.collisions.contains("dataclass")
        {
            std_raw.push(("dataclasses".into(), "from dataclasses import dataclass as _tython_dataclass".into()));
        }
        else { std_from.entry("dataclasses".into()).or_default().insert("dataclass".into()); }
    }
    for sym in &ctx.needed_typing
    {
        if ctx.collisions.contains(sym)
        {
            std_raw.push(("typing".into(), format!("from typing import {sym} as _tython_{sym}")));
        }
        else { std_from.entry("typing".into()).or_default().insert(sym.clone()); }
    }
}
