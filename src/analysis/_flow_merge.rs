//! Control-flow fact joining, mutation invalidation, and assignment narrowing helpers.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::_scope_checks::{collect_target_names, scan_stmts_names};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::narrowing::{drop_var_facts, filter_type, NarrowFacts};
use crate::analysis::scope::ScopeId;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, SubscriptSlice};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, TType};

/// Snapshot of mutable control-flow state (`NarrowFacts` and `unassigned`).
#[derive(Debug, Clone)]
pub(crate) struct FlowState
{
    pub facts: NarrowFacts,
    pub unassigned: HashSet<String>,
}

/// Capture current `facts` and `unassigned` state from `ctx`.
pub(crate) fn save_flow(ctx: &CheckContext) -> FlowState
{
    FlowState { facts: ctx.facts.clone(), unassigned: ctx.unassigned.clone() }
}

/// Filter `flow` so branch-local variables no longer in `ctx.scope` do not leak,
/// while preserving outer unassigned status if a branch locally shadowed an outer var.
pub(crate) fn filter_flow_to_scope(
    mut flow: FlowState,
    branch_scope: ScopeId,
    base_unassigned: &HashSet<String>,
    ctx: &CheckContext,
) -> FlowState
{
    flow.facts.var_types.retain(|k, _| ctx.scopes.lookup(ctx.scope, k).is_some());
    flow.facts.dict_keys.retain(|k, _| ctx.scopes.lookup(ctx.scope, k).is_some());
    flow.facts.excluded_int.retain(|k| ctx.scopes.lookup(ctx.scope, k).is_some());
    flow.unassigned.retain(|k| ctx.scopes.lookup(ctx.scope, k).is_some());
    for name in base_unassigned
    {
        if ctx.scopes.lookup_local(branch_scope, name).is_some()
        {
            flow.unassigned.insert(name.clone());
        }
    }
    flow
}

/// Join `NarrowFacts` from two converging control-flow branches.
pub(crate) fn join_facts(fa: &NarrowFacts, fb: &NarrowFacts, ctx: &CheckContext) -> NarrowFacts
{
    let mut keys: BTreeSet<&String> = fa.var_types.keys().collect();
    keys.extend(fb.var_types.keys());
    let mut var_types = HashMap::new();
    for name in keys
    {
        let Some(sym) = ctx.scopes.lookup(ctx.scope, name) else { continue; };
        let ta = fa.var_types.get(name).cloned().unwrap_or_else(|| sym.ty.clone());
        let tb = fb.var_types.get(name).cloned().unwrap_or_else(|| sym.ty.clone());
        let joined = if ta == sym.ty && is_assignable(&tb, &sym.ty, &ctx.type_env) { sym.ty.clone() }
            else if tb == sym.ty && is_assignable(&ta, &sym.ty, &ctx.type_env) { sym.ty.clone() }
            else { make_union(vec![ta, tb]) };
        if joined != sym.ty { var_types.insert(name.clone(), joined); }
    }
    let mut dict_keys = HashMap::new();
    for (dname, a_keys) in &fa.dict_keys
    {
        if ctx.scopes.lookup(ctx.scope, dname).is_none() { continue; }
        if let Some(b_keys) = fb.dict_keys.get(dname) { let inter: BTreeSet<String> = a_keys.intersection(b_keys).cloned().collect(); if !inter.is_empty() { dict_keys.insert(dname.clone(), inter); } }
    }
    NarrowFacts { var_types, dict_keys, excluded_int: fa.excluded_int.intersection(&fb.excluded_int).cloned().collect() }
}

/// Intersect `surviving` facts with `after` so runtime invalidations in sub-expressions persist.
pub(crate) fn intersect_surviving_facts(surviving: &mut NarrowFacts, after: &NarrowFacts)
{
    surviving.var_types.retain(|k, pv| after.var_types.get(k) == Some(pv));
    surviving.dict_keys.retain(|d, pks| after.dict_keys.get(d).is_some_and(|aks| { pks.retain(|k| aks.contains(k)); !pks.is_empty() }));
    surviving.excluded_int.retain(|k| after.excluded_int.contains(k));
}

/// Drop facts from `surviving` only where `end` invalidated or changed them relative to `start` (`#256`).
pub(crate) fn retain_unmutated_facts(surviving: &mut NarrowFacts, start: &NarrowFacts, end: &NarrowFacts)
{
    surviving.var_types.retain(|k, _| end.var_types.get(k) == start.var_types.get(k));
    surviving.dict_keys.retain(|d, pks| end.dict_keys.get(d).is_some_and(|aks| { pks.retain(|k| aks.contains(k)); !pks.is_empty() }));
    surviving.excluded_int.retain(|k| start.excluded_int.contains(k) == end.excluded_int.contains(k));
}

/// Join both `NarrowFacts` and `unassigned` across two branches.
pub(crate) fn join_flow(a: &FlowState, b: &FlowState, ctx: &CheckContext) -> FlowState
{
    FlowState
    {
        facts: join_facts(&a.facts, &b.facts, ctx),
        unassigned: a.unassigned.union(&b.unassigned).cloned().collect(),
    }
}

fn contains_never(ty: &TType) -> bool
{
    match ty
    {
        TType::Never => true,
        TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => contains_never(e),
        TType::Dict(k, v) => contains_never(k) || contains_never(v),
        TType::Tuple { elems, .. } | TType::Union(elems) => elems.iter().any(contains_never),
        _ => false,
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
    let (mut vars, dicts) = scan_stmts_names(stmts, false);
    for t in extra_targets { collect_target_names(t, &mut vars); }
    let mut out = facts.clone();
    for v in &vars { out = drop_var_facts(&out, v); }
    for d in &dicts { out.dict_keys.remove(d); }
    out
}

/// Walk expression iteratively to collect `NamedExpr` targets and dict-mutating calls.
pub(crate) fn walk_expr_mutations(root: &Expr, vars: &mut HashSet<String>, dicts: &mut HashSet<String>, stop_lambda: bool)
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::NamedExpr { target, value } => { vars.insert(target.clone()); stack.push(value); }
            ExprKind::Lambda { body, .. } => if !stop_lambda { stack.push(body); },
            ExprKind::Unary { operand, .. } | ExprKind::Await(operand)
            | ExprKind::Starred(operand) | ExprKind::Attribute { value: operand, .. } => stack.push(operand),
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values)
            | ExprKind::Set(values) | ExprKind::Tuple(values) => stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
            ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
            ExprKind::Subscript { value, slice } =>
            {
                stack.push(value);
                match slice.as_ref()
                {
                    SubscriptSlice::Index(i) => stack.push(i),
                    SubscriptSlice::Slice { lower, upper, step } =>
                    {
                        for p in [lower, upper, step].into_iter().flatten() { stack.push(p); }
                    }
                }
            }
            ExprKind::Call { func, args, keywords } =>
            {
                if let ExprKind::Attribute { value, attr } = &func.kind
                {
                    if matches!(attr.as_str(), "pop" | "clear" | "popitem")
                    {
                        if let ExprKind::Name(d) = &value.kind { dicts.insert(d.clone()); }
                    }
                }
                stack.push(func); stack.extend(args.iter());
                for (_, kv) in keywords { stack.push(kv); }
            }
            ExprKind::Dict(es) => for (k, v) in es { if let Some(ke) = k { stack.push(ke); } stack.push(v); },
            ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr, .. } = p { stack.push(expr); } },
            ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators }
            | ExprKind::GeneratorExp { elt, generators } =>
            {
                stack.push(elt);
                for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); }
            }
            ExprKind::DictComp { key, value, generators } =>
            {
                stack.push(key); stack.push(value);
                for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); }
            }
            _ => {}
        }
    }
}
