//! Mechanism test suite: control-flow narrowing, definite assignment, `del`, effects, and invalidation matrix.

mod common;
#[path = "flow_narrowing/audit_matrix.rs"]
mod audit_matrix;
#[path = "flow_narrowing/core.rs"]
mod core;
#[path = "flow_narrowing/effect_matrix.rs"]
mod effect_matrix;
#[path = "flow_narrowing/effects_251_253.rs"]
mod effects_251_253;
#[path = "flow_narrowing/effects_255_257.rs"]
mod effects_255_257;
#[path = "flow_narrowing/effects_261_262.rs"]
mod effects_261_262;
#[path = "flow_narrowing/effects_264.rs"]
mod effects_264;
#[path = "flow_narrowing/effects_267.rs"]
mod effects_267;
#[path = "flow_narrowing/effects_audit_251.rs"]
mod effects_audit_251;
#[path = "flow_narrowing/effects_wide_audit.rs"]
mod effects_wide_audit;
#[path = "flow_narrowing/generators_278.rs"]
mod generators_278;
#[path = "flow_narrowing/loops_del_branches.rs"]
mod loops_del_branches;
#[path = "flow_narrowing/union_writes_276.rs"]
mod union_writes_276;
#[path = "flow_narrowing/with_except_gen_293_297_298_299.rs"]
mod with_except_gen_293_297_298_299;
#[path = "flow_narrowing/stdlib_narrowing_304_305.rs"]
mod stdlib_narrowing_304_305;
