//! Lexical symbol table, scope arena, binding results, and scope checks.

pub(crate) mod checks;
pub(crate) mod table;

pub use table::{is_typing_symbol, BindResult, ScopeId, ScopeNode, ScopeTable, Symbol, SymbolKind, TYPING_SYMBOLS};
