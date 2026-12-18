//! Zero-dependency JSON-RPC Language Server Protocol implementation.

mod _hover_walk;
mod _json_parse;
pub mod analysis;
pub mod hover;
pub mod json;
pub mod protocol;
pub mod server;

pub use server::{serve_stdio, TythonLanguageServer};
