//! Single-source-of-truth default-closed effect catalog, type walkers, summaries, and invalidation engine.

pub(crate) mod block_inval;
pub(crate) mod call_inval;
pub(crate) mod catalog;
pub(crate) mod dict_mut_pass;
pub(crate) mod hooks;
pub(crate) mod invalidate;
pub(crate) mod summary;
pub(crate) mod type_walk;

pub(crate) use block_inval::{invalidate_expr_effects, invalidate_stmt_effects};
pub(crate) use call_inval::is_key_preserving_call;
pub(crate) use dict_mut_pass::collect_fn_dict_mutators;
pub(crate) use hooks::{
    check_closure_unbound_reads, invalidate_cm_enter, invalidate_cm_hook, invalidate_decorator,
    invalidate_dict_alias, invalidate_iter, record_aug_dunder_refs, record_cm_hooks,
    record_expr_dunder_refs, record_iter_hooks, record_truthy_hooks,
};
pub(crate) use invalidate::{
    invalidate_call, invalidate_dunders, invalidate_fstring_interp, invalidate_member,
    invalidate_nested_dunders, EffectEnv,
};
pub(crate) use summary::{merge_write_kind, write_kind_of_expr, ClosureFlow, WriteValKind};
