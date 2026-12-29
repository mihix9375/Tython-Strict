//! Mechanism test suite: Python/.pyi codegen, `@boundary` checks, ruff compliance, and build safety.

mod common;
#[path = "codegen_e2e/core.rs"]
mod core;
#[path = "codegen_e2e/regressions.rs"]
mod regressions;
