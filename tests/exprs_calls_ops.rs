//! Mechanism test suite: expressions, calls, builtins, operators, dunders, ordering, and expected-type matrix.

mod common;
#[path = "exprs_calls_ops/core.rs"]
mod core;
#[path = "exprs_calls_ops/expected_probe_matrix.rs"]
mod expected_probe_matrix;
#[path = "exprs_calls_ops/ordering_dunders.rs"]
mod ordering_dunders;
#[path = "exprs_calls_ops/regressions.rs"]
mod regressions;
