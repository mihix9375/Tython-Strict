//! Mechanism test suite: CLI binaries (`tython`, `tython-strict`) and JSON-RPC 2.0 LSP server.

mod common;
#[path = "cli_lsp/cli.rs"]
mod cli;
#[path = "cli_lsp/diagnostics_268.rs"]
mod diagnostics_268;
#[path = "cli_lsp/diagnostics_272.rs"]
mod diagnostics_272;
#[path = "cli_lsp/lsp.rs"]
mod lsp;
