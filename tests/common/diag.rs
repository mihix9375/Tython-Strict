//! Diagnostic assertion helpers preserving `codes` (all) vs `err_codes` (`Severity::Error`).

use tython::analysis::checker::{check_source, CheckResult};
use tython::diagnostics::Severity;

pub fn check_src(src: &str) -> CheckResult
{
    check_source(src, "repro.typy")
}

pub fn codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter().map(|d| d.code).collect()
}

pub fn codes_named(src: &str, filename: &str) -> Vec<String>
{
    check_source(src, filename).diagnostics.into_iter().map(|d| d.code).collect()
}

pub fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

pub fn err_msgs(src: &str) -> Vec<(String, String)>
{
    check_source(src, "repro.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message))
        .collect()
}

pub fn warn_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.code)
        .collect()
}

pub fn has_err(src: &str, code: &str) -> bool
{
    err_codes(src).iter().any(|c| c == code)
}

pub fn no_err(src: &str) -> bool
{
    err_codes(src).is_empty()
}
