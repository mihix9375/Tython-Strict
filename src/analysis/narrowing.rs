//! Control-flow narrowing and path-termination analysis for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::_narrow_rules::{narrow_compare_parts, narrow_isinstance};
use crate::syntax::ast::{BoolOpKind, Expr, ExprKind, NodeId, PatternKind, Stmt, StmtKind, UnaryOp};
use crate::types::subtyping::{narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, TType};

pub use crate::analysis::_narrow_rules::{canonical_key, filter_type};

/// Type overrides and guaranteed dict-key membership in a control-flow branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NarrowFacts
{
    pub var_types: HashMap<String, TType>,
    pub dict_keys: HashMap<String, BTreeSet<String>>,
    pub excluded_int: BTreeSet<String>,
}

/// Return an empty `NarrowFacts` instance.
pub fn empty_facts() -> NarrowFacts { NarrowFacts::default() }

/// Merge `extra` narrowing facts on top of `base` facts.
pub fn combine_facts(base: &NarrowFacts, extra: &NarrowFacts) -> NarrowFacts
{
    if extra.var_types.is_empty() && extra.dict_keys.is_empty() && extra.excluded_int.is_empty() { return base.clone(); }
    let mut vt = base.var_types.clone();
    for (k, v) in &extra.var_types { vt.insert(k.clone(), v.clone()); }
    let mut dk = base.dict_keys.clone();
    for (k, keys) in &extra.dict_keys { dk.entry(k.clone()).or_default().extend(keys.iter().cloned()); }
    let mut ex = base.excluded_int.clone();
    ex.extend(extra.excluded_int.iter().cloned());
    NarrowFacts { var_types: vt, dict_keys: dk, excluded_int: ex }
}

/// Invalidate narrowed type and key facts mentioning variable `name`.
pub fn drop_var_facts(facts: &NarrowFacts, name: &str) -> NarrowFacts
{
    let vt = facts.var_types.iter().filter(|(k, _)| k.as_str() != name).map(|(k, v)| (k.clone(), v.clone())).collect();
    let key_token = format!("name:{name}");
    let mut dk = HashMap::new();
    for (d_name, keys) in &facts.dict_keys
    {
        if d_name == name { continue; }
        let filtered: BTreeSet<String> = keys.iter().filter(|k| *k != &key_token).cloned().collect();
        if !filtered.is_empty() { dk.insert(d_name.clone(), filtered); }
    }
    let ex = facts.excluded_int.iter().filter(|k| k.as_str() != name).cloned().collect();
    NarrowFacts { var_types: vt, dict_keys: dk, excluded_int: ex }
}

/// Compute `(then_facts, else_facts)` using full `CheckContext` invalidation precision (`#222`, `#251`, `#252`).
pub(crate) fn extract_narrowing_ctx(test: &Expr, ctx: &crate::analysis::check_ctx::CheckContext) -> (NarrowFacts, NarrowFacts)
{
    extract_narrowing_impl(test, &|n| ctx.lookup_var(n), &|n| ctx.facts.excluded_int.contains(n), &|e| crate::analysis::builtins::resolve_type_expr(e, ctx), &ctx.type_env, Some(ctx))
}

/// Compute `(then_facts, else_facts)` implied by a boolean condition expression.
pub fn extract_narrowing(test: &Expr, lookup_var: &dyn Fn(&str) -> Option<TType>, resolve_cls: &dyn Fn(&Expr) -> Option<TType>, type_env: &TypeEnv) -> (NarrowFacts, NarrowFacts)
{
    extract_narrowing_impl(test, lookup_var, &|_| false, resolve_cls, type_env, None)
}

fn extract_narrowing_impl(test: &Expr, lookup_var: &dyn Fn(&str) -> Option<TType>, not_int: &dyn Fn(&str) -> bool, resolve_cls: &dyn Fn(&Expr) -> Option<TType>, type_env: &TypeEnv, ctx_opt: Option<&crate::analysis::check_ctx::CheckContext>) -> (NarrowFacts, NarrowFacts)
{
    let mut invert = false;
    let mut cur = test;
    while let ExprKind::Unary { op: UnaryOp::Not, operand } = &cur.kind { invert = !invert; cur = operand; }
    let (t_f, e_f) = match &cur.kind
    {
        ExprKind::BoolOp { op, values } => narrow_boolop(*op, values, lookup_var, not_int, resolve_cls, type_env, ctx_opt),
        ExprKind::Name(id) | ExprKind::NamedExpr { target: id, .. } =>
        {
            let mut tf = empty_facts();
            if let Some(c) = lookup_var(id)
            {
                let cr = resolve_type(&c, type_env);
                let n = narrow_none(&cr, false);
                if n != cr { tf.var_types.insert(id.clone(), n); }
            }
            (tf, empty_facts())
        }
        ExprKind::Call { .. } =>
        {
            let (pos, neg, neg_ni) = narrow_isinstance(cur, lookup_var, not_int, resolve_cls, type_env);
            (NarrowFacts { var_types: pos, dict_keys: HashMap::new(), excluded_int: BTreeSet::new() }, NarrowFacts { var_types: neg, dict_keys: HashMap::new(), excluded_int: neg_ni })
        }
        ExprKind::Compare { .. } =>
        {
            let (tv, ev, td, ed) = narrow_compare_parts(cur, lookup_var, type_env);
            (NarrowFacts { var_types: tv, dict_keys: td, excluded_int: BTreeSet::new() }, NarrowFacts { var_types: ev, dict_keys: ed, excluded_int: BTreeSet::new() })
        }
        _ => (empty_facts(), empty_facts()),
    };
    if invert { (e_f, t_f) } else { (t_f, e_f) }
}

fn narrow_boolop(op: BoolOpKind, values: &[Expr], lookup_var: &dyn Fn(&str) -> Option<TType>, not_int: &dyn Fn(&str) -> bool, resolve_cls: &dyn Fn(&Expr) -> Option<TType>, type_env: &TypeEnv, ctx_opt: Option<&crate::analysis::check_ctx::CheckContext>) -> (NarrowFacts, NarrowFacts)
{
    let (mut acc, is_and, mut or_thens) = (empty_facts(), op == BoolOpKind::And, Vec::new());
    for val in values
    {
        let (t_f, e_f) = extract_narrowing_impl(val, &|name| acc.var_types.get(name).cloned().or_else(|| lookup_var(name)), &|name| acc.excluded_int.contains(name) || not_int(name), resolve_cls, type_env, ctx_opt);
        if !is_and { or_thens.push(t_f.clone()); }
        acc = combine_facts(&acc, if is_and { &t_f } else { &e_f });
        crate::analysis::_narrow_cmp::invalidate_expr_facts_opt(val, &mut acc, ctx_opt);
    }
    if is_and { (acc, empty_facts()) } else { (join_or_then(&or_thens), acc) }
}

fn join_or_then(branches: &[NarrowFacts]) -> NarrowFacts
{
    let Some(first) = branches.first() else { return empty_facts(); };
    let vt = first.var_types.keys().filter(|k| branches.iter().all(|b| b.var_types.contains_key(*k)))
        .map(|k| (k.clone(), make_union(branches.iter().filter_map(|b| b.var_types.get(k).cloned()).collect()))).collect();
    let dk = first.dict_keys.iter().filter_map(|(d, fk)|
    {
        let c: BTreeSet<String> = fk.iter().filter(|k| branches.iter().all(|b| b.dict_keys.get(d).is_some_and(|ks| ks.contains(*k)))).cloned().collect();
        if c.is_empty() { None } else { Some((d.clone(), c)) }
    }).collect();
    let ex = first.excluded_int.iter().filter(|k| branches.iter().all(|b| b.excluded_int.contains(*k))).cloned().collect();
    NarrowFacts { var_types: vt, dict_keys: dk, excluded_int: ex }
}

pub(crate) fn contains_break(stmts: &[Stmt]) -> bool
{
    let mut stack: Vec<&Stmt> = stmts.iter().collect();
    while let Some(s) = stack.pop()
    {
        match &s.kind
        {
            StmtKind::Break => return true,
            StmtKind::If { body, orelse, .. } => { stack.extend(body.iter()); stack.extend(orelse.iter()); }
            StmtKind::For { orelse, .. } | StmtKind::While { orelse, .. } => stack.extend(orelse.iter()),
            StmtKind::With { body, .. } => stack.extend(body.iter()),
            StmtKind::Match { cases, .. } => for c in cases { stack.extend(c.body.iter()); },
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                stack.extend(body.iter()); stack.extend(orelse.iter()); stack.extend(finalbody.iter());
                for h in handlers { stack.extend(h.body.iter()); }
            }
            _ => {}
        }
    }
    false
}

/// Return `true` if control flow cannot fall off the end of `stmts`.
pub fn block_terminates(stmts: &[Stmt], exhausted_matches: &HashSet<NodeId>) -> bool
{
    block_terminates_inner(stmts, exhausted_matches, None)
}

/// Return `true` if control flow terminates via returns, raises, `Never` calls, or infinite loops.
pub(crate) fn block_terminates_with_never(
    stmts: &[Stmt],
    exhausted_matches: &HashSet<NodeId>,
    expr_types: &HashMap<NodeId, TType>,
) -> bool
{
    block_terminates_inner(stmts, exhausted_matches, Some(expr_types))
}

fn block_terminates_inner(stmts: &[Stmt], ex: &HashSet<NodeId>, et: Option<&HashMap<NodeId, TType>>) -> bool
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::Return { .. } | StmtKind::Raise { .. } | StmtKind::Break | StmtKind::Continue => return true,
            StmtKind::ExprStmt(e) if et.and_then(|m| m.get(&e.id)).is_some_and(|t| matches!(t, TType::Never)) => return true,
            StmtKind::While { test, body, orelse } =>
            {
                if et.is_some() && matches!(test.kind, ExprKind::Bool(true)) && !contains_break(body) && orelse.is_empty() { return true; }
                if !orelse.is_empty() && !contains_break(body) && block_terminates_inner(orelse, ex, et) { return true; }
            }
            StmtKind::For { body, orelse, .. } if !orelse.is_empty() && !contains_break(body) && block_terminates_inner(orelse, ex, et) => return true,
            StmtKind::With { body, .. } if block_terminates_inner(body, ex, et) => return true,
            StmtKind::If { body, orelse, .. } if !orelse.is_empty() && block_terminates_inner(body, ex, et) && block_terminates_inner(orelse, ex, et) => return true,
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                if !finalbody.is_empty() && block_terminates_inner(finalbody, ex, et) { return true; }
                let norm = block_terminates_inner(body, ex, et) || (!orelse.is_empty() && block_terminates_inner(orelse, ex, et));
                if norm && handlers.iter().all(|h| block_terminates_inner(&h.body, ex, et)) { return true; }
            }
            StmtKind::Match { cases, .. } =>
            {
                let catchall = cases.iter().any(|c| c.guard.is_none() && matches!(&c.pattern.kind, PatternKind::MatchAs { pattern: None, .. }));
                if !cases.is_empty() && (ex.contains(&stmt.id) || catchall) && cases.iter().all(|c| block_terminates_inner(&c.body, ex, et)) { return true; }
            }
            _ => {}
        }
    }
    false
}
