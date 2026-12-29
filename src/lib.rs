//! Tython Strict: Rust compiler, checker, code generator, and LSP for `.typy`.

pub mod analysis;
pub mod cli;
pub mod codegen;
pub mod diagnostics;
pub mod lsp;
pub mod syntax;
pub mod types;
pub(crate) mod util;
