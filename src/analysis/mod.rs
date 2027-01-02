//! Semantic analysis (binder, module loader, narrowing, type checker).

pub(crate) mod ast_walk;
pub mod builtins;
pub mod builtins_types;
pub mod check_ctx;
pub mod checker;
pub(crate) mod constraints;
pub mod decls;
pub(crate) mod dep_order;
pub(crate) mod effects;
pub mod expr;
pub mod flow;
pub(crate) mod init;
pub mod modules;
pub mod narrowing;
pub mod pattern_match;
pub mod scope;
pub mod stmt;
pub mod type_resolve;
pub(crate) mod type_resolve_ext;
pub mod type_subst;

pub use decls::binder;
pub use expr::{calls as call_check, check as expr_check, literals as lit_check, subscript as subscript_check};
pub use modules::{loader as module_loader, pyi as pyi_loader};
pub use pattern_match as match_check;
pub use stmt as stmt_check;
