//! Pretty diagnostic renderer with source snippet, tab/CJK-aware carets, and hints.

use std::collections::HashMap;
use std::fs;

use crate::diagnostics::{Diagnostic, Severity};

/// Caches source file contents for lazy diagnostic snippet rendering.
#[derive(Debug, Default)]
pub struct SourceCache
{
    files: HashMap<String, Option<String>>,
}

impl SourceCache
{
    /// Preload an already-read file's source text into the cache.
    pub fn preload(&mut self, path: impl Into<String>, src: impl Into<String>)
    {
        self.files.insert(path.into(), Some(src.into()));
    }

    /// Retrieve source text for `path`, reading lazily from disk once if missing.
    pub fn get(&mut self, path: &str) -> Option<&str>
    {
        if !self.files.contains_key(path)
        {
            self.files.insert(path.to_string(), fs::read_to_string(path).ok());
        }
        self.files.get(path).and_then(|o| o.as_deref())
    }
}

fn char_width(c: char) -> usize
{
    if c == '\t' { return 4; }
    let cp = c as u32;
    let wide = matches!(
        cp,
        0x1100..=0x115F | 0x2E80..=0x9FFF | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF | 0xFF01..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF
    );
    if wide { 2 } else { 1 }
}

/// Render a diagnostic in Rust-style multi-line snippet format.
pub fn render_pretty(diag: &Diagnostic, source: Option<&str>) -> String
{
    let sev = match diag.severity { Severity::Error => "error", Severity::Warning => "warning" };
    let line_s = diag.line.to_string();
    let pad = " ".repeat(line_s.len());
    let mut out = format!("{sev}[{}]: {}\n{pad}--> {}:{}:{}", diag.code, diag.message, diag.file, diag.line, diag.col);
    let src_line = source.and_then(|src|
    {
        if diag.line == 0 { return None; }
        let clean = src.strip_prefix('\u{FEFF}').unwrap_or(src);
        clean.split('\n').nth(diag.line - 1).map(|l| l.strip_suffix('\r').unwrap_or(l))
    });
    let Some(raw_line) = src_line else
    {
        if let Some(h) = &diag.hint { out.push_str(&format!("\n{pad} = {h}")); }
        return out;
    };
    let chars: Vec<char> = raw_line.chars().collect();
    let start_idx = diag.col.saturating_sub(1);
    let char_len = if diag.end_line == diag.line && diag.end_col > diag.col { diag.end_col - diag.col }
    else if diag.end_line > diag.line { chars.len().saturating_sub(start_idx).max(1) }
    else { 1 };
    let clamped_start = start_idx.min(chars.len());
    let clamped_end = start_idx.saturating_add(char_len).min(chars.len());
    let vis_start: usize = chars[..clamped_start].iter().map(|&c| char_width(c)).sum::<usize>() + start_idx.saturating_sub(chars.len());
    let vis_len: usize = chars[clamped_start..clamped_end].iter().map(|&c| char_width(c)).sum::<usize>().max(1);
    let expanded = raw_line.replace('\t', "    ");
    out.push_str(&format!("\n{pad} |\n{line_s} | {expanded}\n{pad} | {}{}", " ".repeat(vis_start), "^".repeat(vis_len)));
    if let Some(h) = &diag.hint { out.push_str(&format!(" {h}")); }
    out
}
