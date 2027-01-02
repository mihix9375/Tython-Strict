//! Mechanism test suite: lexer, parser, annotations, f-strings, escapes, and syntax errors.

mod common;
#[path = "syntax/core.rs"]
mod core;
#[path = "syntax/compat_279_280_281_283_287.rs"]
mod compat_279_280_281_283_287;
#[path = "syntax/regressions.rs"]
mod regressions;
