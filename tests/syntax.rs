//! Mechanism test suite: lexer, parser, annotations, f-strings, escapes, and syntax errors.

mod common;
#[path = "syntax/core.rs"]
mod core;
#[path = "syntax/regressions.rs"]
mod regressions;
