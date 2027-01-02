//! Unused-import filtering for `.pyi` and import-group assembly helpers.

use std::collections::{BTreeMap, BTreeSet};

use crate::syntax::ast::{Stmt, StmtKind};

/// Format a `from <mod> import <names>` statement, wrapping > 100 chars.
pub(super) fn format_from_line(mod_name: &str, names: &[String]) -> Vec<String>
{
    let line = format!("from {mod_name} import {}", names.join(", "));
    if line.len() <= 100 { return vec![line]; }
    let mut out = vec![format!("from {mod_name} import (")];
    for n in names { out.push(format!("    {n},")); }
    out.push(")".into());
    out
}

/// Merge plain imports, grouped `from` imports, and aliased `raw` imports in ruff `I001` order.
pub(super) fn merge_import_group(
    plain: BTreeSet<String>,
    from_map: BTreeMap<String, BTreeSet<String>>,
    mut raw: Vec<(String, String)>,
) -> Vec<String>
{
    raw.sort();
    raw.dedup();
    let mut items: Vec<(String, u8, String)> = raw.into_iter().map(|(m, l)| { let r = if l.ends_with(" import *") { 0u8 } else { 2u8 }; (m, r, l) }).collect();
    for (m, names) in from_map
    {
        let sorted: Vec<String> = names.into_iter().collect();
        for line in format_from_line(&m, &sorted) { items.push((m.clone(), 1u8, line)); }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<String> = plain.into_iter().collect();
    out.extend(items.into_iter().map(|(_, _, l)| l));
    out
}

/// Join non-empty import groups with single blank lines.
pub(super) fn join_import_groups<const N: usize>(groups: [Vec<String>; N]) -> Vec<String>
{
    let mut out = Vec::new();
    for grp in groups.into_iter().filter(|g| !g.is_empty())
    {
        if !out.is_empty() { out.push(String::new()); }
        out.extend(grp);
    }
    out
}

/// Keep only imported symbols referenced in the emitted `.pyi` stub body.
pub(super) fn filter_used_imports(imports: &[Stmt], used_text: &str) -> Vec<Stmt>
{
    if used_text.is_empty() { return Vec::new(); }
    let mut kept = Vec::new();
    for imp in imports
    {
        match &imp.kind
        {
            StmtKind::Import { names } =>
            {
                let used: Vec<_> = names.iter().filter(|(name, alias)|
                {
                    let word = alias.as_deref().unwrap_or_else(|| name.split('.').next().unwrap_or(name));
                    contains_word(used_text, word)
                }).cloned().collect();
                if !used.is_empty()
                {
                    kept.push(Stmt { id: imp.id, span: imp.span, kind: StmtKind::Import { names: used } });
                }
            }
            StmtKind::ImportFrom { module, names, level } =>
            {
                let used: Vec<_> = names.iter().filter(|(name, alias)|
                {
                    name == "*" || contains_word(used_text, alias.as_deref().unwrap_or(name.as_str()))
                }).cloned().collect();
                if !used.is_empty()
                {
                    kept.push(Stmt
                    {
                        id: imp.id,
                        span: imp.span,
                        kind: StmtKind::ImportFrom { module: module.clone(), names: used, level: *level },
                    });
                }
            }
            _ => {}
        }
    }
    kept
}

fn contains_word(text: &str, word: &str) -> bool
{
    if word.is_empty() { return false; }
    let is_word_ch = |c: char| c.is_alphanumeric() || c == '_';
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(word)
    {
        let start = offset + rel;
        let end = start + word.len();
        let left_ok = text[..start].chars().next_back().is_none_or(|c| !is_word_ch(c));
        let right_ok = text[end..].chars().next().is_none_or(|c| !is_word_ch(c));
        if left_ok && right_ok { return true; }
        offset = start + word.chars().next().map_or(1, char::len_utf8);
    }
    false
}
