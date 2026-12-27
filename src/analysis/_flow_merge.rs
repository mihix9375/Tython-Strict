//! Forwarding compatibility shim (moved to `crate::analysis::flow`).

pub(crate) use crate::analysis::flow::state::walk_expr_mutations;
pub(crate) use crate::analysis::flow::{
    filter_flow_to_scope, invalidate_mutations, join_facts, join_flow, narrow_assigned_type,
    save_flow, FlowState,
};

pub(crate) fn intersect_surviving_facts(surviving: &mut crate::analysis::flow::NarrowFacts, after: &crate::analysis::flow::NarrowFacts)
{
    surviving.intersect_surviving(after);
}
