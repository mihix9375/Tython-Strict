//! Diagnostic data structures and compiler error formatting for Tython.

use std::fmt;

/// Diagnostic severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity
{
    Error,
    Warning,
}

/// Single compiler diagnostic anchored to a 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic
{
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub code: String,
    pub message: String,
    pub severity: Severity,
}

impl Diagnostic
{
    /// Create a new error diagnostic.
    pub fn error(file: impl Into<String>, line: usize, col: usize, code: &str, msg: impl Into<String>) -> Self
    {
        Self
        {
            file: file.into(),
            line,
            col,
            code: code.to_string(),
            message: msg.into(),
            severity: Severity::Error,
        }
    }

    /// Create a new warning diagnostic.
    pub fn warning(file: impl Into<String>, line: usize, col: usize, code: &str, msg: impl Into<String>) -> Self
    {
        Self { file: file.into(), line, col, code: code.to_string(), message: msg.into(), severity: Severity::Warning }
    }

    /// Format diagnostic in standard `file:line:col: severity[code] message` format.
    pub fn format(&self) -> String
    {
        let sev = match self.severity
        {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        format!("{}:{}:{}: {}[{}] {}", self.file, self.line, self.col, sev, self.code, self.message)
    }
}

impl fmt::Display for Diagnostic
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result
    {
        f.write_str(&self.format())
    }
}
