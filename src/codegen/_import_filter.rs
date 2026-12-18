//! Unused-import filtering for `.pyi` stub emission.

use crate::syntax::ast::{Stmt, StmtKind};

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
