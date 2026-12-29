//! Diagnostic data structures and compiler error formatting for Tython.

pub mod render;

use std::fmt;

use crate::syntax::token::Span;

pub use render::SourceCache;

/// Diagnostic severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity
{
    Error,
    Warning,
}

/// Output format for CLI diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagFormat
{
    #[default]
    Pretty,
    Short,
}

/// Single compiler diagnostic anchored to a 1-based span.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic
{
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub code: String,
    pub message: String,
    pub severity: Severity,
    pub hint: Option<String>,
}

impl Diagnostic
{
    /// Create a new error diagnostic at a 1-based point position.
    pub fn error(file: impl Into<String>, line: usize, col: usize, code: &str, msg: impl Into<String>) -> Self
    {
        Self
        {
            file: file.into(), line, col, end_line: line, end_col: col,
            code: code.to_string(), message: msg.into(), severity: Severity::Error, hint: None,
        }
    }

    /// Create a new error diagnostic preserving the full 1-based `Span`.
    pub fn error_span(file: impl Into<String>, span: Span, code: &str, msg: impl Into<String>) -> Self
    {
        Self
        {
            file: file.into(), line: span.line, col: span.col, end_line: span.end_line, end_col: span.end_col,
            code: code.to_string(), message: msg.into(), severity: Severity::Error, hint: None,
        }
    }

    /// Create a new warning diagnostic at a 1-based point position.
    pub fn warning(file: impl Into<String>, line: usize, col: usize, code: &str, msg: impl Into<String>) -> Self
    {
        Self
        {
            file: file.into(), line, col, end_line: line, end_col: col,
            code: code.to_string(), message: msg.into(), severity: Severity::Warning, hint: None,
        }
    }

    /// Attach a short remediation hint to this diagnostic.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self
    {
        self.hint = Some(hint.into());
        self
    }

    /// Format diagnostic in compact `file:line:col: severity[code] message` format.
    pub fn format_short(&self) -> String
    {
        let sev = match self.severity { Severity::Error => "error", Severity::Warning => "warning" };
        format!("{}:{}:{}: {}[{}] {}", self.file, self.line, self.col, sev, self.code, self.message)
    }

    /// Format diagnostic in standard short format.
    pub fn format(&self) -> String { self.format_short() }

    /// Format diagnostic with source snippet, caret underline, and optional hint.
    pub fn format_pretty(&self, source: Option<&str>) -> String { render::render_pretty(self, source) }
}

impl fmt::Display for Diagnostic
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.format_short()) }
}
