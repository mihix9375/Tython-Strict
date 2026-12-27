//! Control-flow state snapshots, loop frames, and branch merging helpers.

use std::collections::{HashMap, HashSet};

use crate::analysis::ast_walk::collect_target_names;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::flow::facts::NarrowFacts;
use crate::analysis::flow::narrow_rules::filter_type;
use crate::analysis::scope::ScopeId;
use crate::syntax::ast::{Expr, Stmt};
use crate::types::query::contains_never;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::TType;

/// Snapshot of mutable control-flow state (`NarrowFacts`, `unassigned`, and closure `fn_aliases`).
#[derive(Debug, Default, Clone)]
pub(crate) struct FlowState
{
    pub facts: NarrowFacts,
    pub unassigned: HashSet<String>,
    pub fn_aliases: HashMap<String, String>,
}

/// Capture current `FlowState` from `ctx`.
pub(crate) fn save_flow(ctx: &CheckContext) -> FlowState { ctx.flow.clone() }

/// Filter `flow` so branch-local or locally shadowed variables never leak to `ctx.scope`.
pub(crate) fn filter_flow_to_scope(
    mut flow: FlowState,
    branch_scope: ScopeId,
    base_unassigned: &HashSet<String>,
    ctx: &CheckContext,
) -> FlowState
{
    flow.facts.restrict_to_scope(branch_scope, ctx.scope, &ctx.scopes);
    flow.unassigned.retain(|k| ctx.scopes.lookup(ctx.scope, k).is_some());
    flow.fn_aliases.retain(|k, _| ctx.scopes.lookup(ctx.scope, k).is_some() && ctx.scopes.lookup_local(branch_scope, k).is_none());
    for name in base_unassigned
    {
        if ctx.scopes.lookup_local(branch_scope, name).is_some() { flow.unassigned.insert(name.clone()); }
    }
    flow
}

/// Join `NarrowFacts` from two converging control-flow branches.
pub(crate) fn join_facts(fa: &NarrowFacts, fb: &NarrowFacts, ctx: &CheckContext) -> NarrowFacts
{
    fa.join(fb, &ctx.scopes, ctx.scope, &ctx.type_env)
}

/// Join `FlowState` (`facts`, `unassigned`, and consistent `fn_aliases`) across two branches.
pub(crate) fn join_flow(a: &FlowState, b: &FlowState, ctx: &CheckContext) -> FlowState
{
    let fn_aliases = a.fn_aliases.iter()
        .filter(|(k, v)| b.fn_aliases.get(*k) == Some(*v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    FlowState
    {
        facts: join_facts(&a.facts, &b.facts, ctx),
        unassigned: a.unassigned.union(&b.unassigned).cloned().collect(),
        fn_aliases,
    }
}

/// Compute a narrower type override when assigning `val_t` to a `Union` or `Unknown` binding.
pub(crate) fn narrow_assigned_type(declared: &TType, val_t: &TType, env: &TypeEnv) -> Option<TType>
{
    let decl_res = resolve_type(declared, env);
    if !matches!(decl_res, TType::Union(_) | TType::Unknown) { return None; }
    let val_res = resolve_type(val_t, env);
    if matches!(val_res, TType::Unknown) || contains_never(&val_res) { return None; }
    if matches!(decl_res, TType::Unknown)
    {
        return if is_assignable(&val_res, &decl_res, env) { Some(val_res) } else { None };
    }
    let narrowed = filter_type(&decl_res, &val_res, env, true);
    if !matches!(narrowed, TType::Never) && narrowed != decl_res { Some(narrowed) } else { None }
}

/// Drop narrowing facts for all variables and dict keys mutated inside `stmts` (plus `extra_targets`).
pub(crate) fn invalidate_mutations(stmts: &[Stmt], extra_targets: &[&Expr], facts: &NarrowFacts) -> NarrowFacts
{
    let (mut vars, dicts) = crate::analysis::_scope_checks::scan_stmts_names(stmts, false);
    for t in extra_targets { collect_target_names(t, &mut vars); }
    let mut out = facts.clone();
    for v in &vars { out.invalidate_var(v); }
    for d in &dicts { out.remove_dict(d); }
    out
}

/// Walk expression iteratively to collect `NamedExpr` targets and dict-mutating calls.
pub(crate) fn walk_expr_mutations(root: &Expr, vars: &mut HashSet<String>, dicts: &mut HashSet<String>, stop_lambda: bool)
{
    use crate::syntax::ast::ExprKind;
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::NamedExpr { target, .. } => { vars.insert(target.clone()); }
            ExprKind::Call { func, .. } =>
            {
                if let ExprKind::Attribute { value, attr } = &func.kind
                {
                    if matches!(attr.as_str(), "pop" | "clear" | "popitem")
                    {
                        if let ExprKind::Name(d) = &value.kind { dicts.insert(d.clone()); }
                    }
                }
            }
            _ => {}
        }
        crate::analysis::ast_walk::for_each_expr_child(cur, !stop_lambda, &mut |child| stack.push(child));
    }
}
