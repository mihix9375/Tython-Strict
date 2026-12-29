//! Code generation (`.py`, `.pyi` stubs, and runtime `@boundary` checks).

mod _boundary_lookup;
mod _boundary_rec;
mod _collision;
mod _ctrl_emit;
mod _expr_ops;
mod _global_expr;
mod _global_scan;
mod _import_emit;
mod _import_filter;
mod _pat_emit;
mod _py_repr;
mod _pyi_if;
mod _spec_wrap;
pub(crate) mod _stdlib;
mod _stmt_emit;
mod _td_quote;
mod _ttype_emit;

pub mod boundary;
pub mod emit_common;
pub mod expr_emit;
pub mod py_emit;
pub mod pyi_emit;
pub mod runtime;
pub mod shape_collect;
pub mod type_emit;

pub use py_emit::{emit_python, GENERATED_HEADER};
pub use pyi_emit::emit_pyi;
pub use runtime::get_standalone_runtime_source;
