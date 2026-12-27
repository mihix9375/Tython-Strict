//! Encapsulated control-flow state, narrowing facts, speculative probing, and termination analysis.

pub mod facts;
pub(crate) mod merge;
pub(crate) mod narrow;
pub(crate) mod narrow_cmp;
pub(crate) mod narrow_rules;
pub(crate) mod probe;
pub(crate) mod state;
pub(crate) mod term;

pub use facts::{combine_facts, drop_var_facts, empty_facts, NarrowFacts};
pub use narrow::{extract_narrowing, extract_narrowing_ctx};
pub use narrow_rules::{canonical_key, filter_type};
pub(crate) use state::{
    filter_flow_to_scope, invalidate_mutations, join_facts, join_flow, narrow_assigned_type,
    save_flow, FlowState,
};
pub use term::block_terminates;
pub(crate) use term::{block_terminates_with_never, contains_break};
