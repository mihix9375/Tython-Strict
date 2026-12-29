//! Public narrowing facade (re-exporting `crate::analysis::flow`).

pub use crate::analysis::flow::{
    block_terminates, canonical_key, combine_facts, drop_var_facts, empty_facts,
    extract_narrowing, extract_narrowing_ctx, filter_type, NarrowFacts,
};
pub(crate) use crate::analysis::flow::{block_terminates_with_never, contains_break};
