//! Mechanism test suite: types, subtyping, generics, MRO, substitution, and invariants matrix.

mod common;
#[path = "types_subtyping/core.rs"]
mod core;
#[path = "types_subtyping/generics_overload_284_285.rs"]
mod generics_overload_284_285;
#[path = "types_subtyping/invariants_matrix.rs"]
mod invariants_matrix;
#[path = "types_subtyping/regressions.rs"]
mod regressions;
