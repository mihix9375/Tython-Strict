//! Mechanism test suite: CLI binaries (`tython`, `tython-strict`) and JSON-RPC 2.0 LSP server.

mod common;
#[path = "cli_lsp/cli.rs"]
mod cli;
#[path = "cli_lsp/lsp.rs"]
mod lsp;
