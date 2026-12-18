//! Control-flow narrowing and path-termination analysis for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::_narrow_rules::{narrow_compare_parts, narrow_isinstance};
use crate::syntax::ast::{BoolOpKind, Expr, ExprKind, NodeId, PatternKind, Stmt, StmtKind, UnaryOp};
use crate::types::subtyping::{narrow_none, resolve_type, TypeEnv};
use crate::types::TType;

pub use crate::analysis::_narrow_rules::{canonical_key, filter_type};

/// Type overrides and guaranteed dict-key membership in a control-flow branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NarrowFacts
{
    pub var_types: HashMap<String, TType>,
    pub dict_keys: HashMap<String, BTreeSet<String>>,
}

/// Return an empty `NarrowFacts` instance.
pub fn empty_facts() -> NarrowFacts
{
    NarrowFacts::default()
}

/// Merge `extra` narrowing facts on top of `base` facts.
pub fn combine_facts(base: &NarrowFacts, extra: &NarrowFacts) -> NarrowFacts
{
    if extra.var_types.is_empty() && extra.dict_keys.is_empty() { return base.clone(); }
    let mut vt = base.var_types.clone();
    for (k, v) in &extra.var_types { vt.insert(k.clone(), v.clone()); }
    let mut dk = base.dict_keys.clone();
    for (k, keys) in &extra.dict_keys
    {
        dk.entry(k.clone()).or_default().extend(keys.iter().cloned());
    }
    NarrowFacts { var_types: vt, dict_keys: dk }
}

/// Invalidate narrowed type and key facts mentioning variable `name`.
pub fn drop_var_facts(facts: &NarrowFacts, name: &str) -> NarrowFacts
{
    let vt = facts.var_types.iter().filter(|(k, _)| k.as_str() != name)
        .map(|(k, v)| (k.clone(), v.clone())).collect();
    let key_token = format!("name:{name}");
    let mut dk = HashMap::new();
    for (d_name, keys) in &facts.dict_keys
    {
        if d_name == name { continue; }
        let filtered: BTreeSet<String> = keys.iter().filter(|k| *k != &key_token).cloned().collect();
        if !filtered.is_empty() { dk.insert(d_name.clone(), filtered); }
    }
    NarrowFacts { var_types: vt, dict_keys: dk }
}

/// Compute `(then_facts, else_facts)` implied by a boolean condition expression.
pub fn extract_narrowing(
    test: &Expr,
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
) -> (NarrowFacts, NarrowFacts)
{
    match &test.kind
    {
        ExprKind::Unary { op: UnaryOp::Not, operand } =>
        {
            let (t_f, e_f) = extract_narrowing(operand, lookup_var, resolve_cls, type_env);
            (e_f, t_f)
        }
        ExprKind::BoolOp { op, values } => narrow_boolop(*op, values, lookup_var, resolve_cls, type_env),
        ExprKind::Name(id) =>
        {
            if let Some(cur) = lookup_var(id)
            {
                let narrowed = narrow_none(&resolve_type(&cur, type_env), false);
                if narrowed != cur
                {
                    let mut vt = HashMap::new();
                    vt.insert(id.clone(), narrowed);
                    return (NarrowFacts { var_types: vt, dict_keys: HashMap::new() }, empty_facts());
                }
            }
            (empty_facts(), empty_facts())
        }
        ExprKind::Call { .. } =>
        {
            let (pos, neg) = narrow_isinstance(test, lookup_var, resolve_cls, type_env);
            (
                NarrowFacts { var_types: pos, dict_keys: HashMap::new() },
                NarrowFacts { var_types: neg, dict_keys: HashMap::new() },
            )
        }
        ExprKind::Compare { .. } =>
        {
            let (t_vt, e_vt, t_dk, e_dk) = narrow_compare_parts(test, lookup_var, type_env);
            (
                NarrowFacts { var_types: t_vt, dict_keys: t_dk },
                NarrowFacts { var_types: e_vt, dict_keys: e_dk },
            )
        }
        _ => (empty_facts(), empty_facts()),
    }
}

fn narrow_boolop(
    op: BoolOpKind,
    values: &[Expr],
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
) -> (NarrowFacts, NarrowFacts)
{
    let mut acc = empty_facts();
    let is_and = op == BoolOpKind::And;
    for val in values
    {
        let (t_f, e_f) = {
            let cur_lookup = |name: &str| -> Option<TType>
            {
                acc.var_types.get(name).cloned().or_else(|| lookup_var(name))
            };
            extract_narrowing(val, &cur_lookup, resolve_cls, type_env)
        };
        acc = combine_facts(&acc, if is_and { &t_f } else { &e_f });
    }
    if is_and { (acc, empty_facts()) } else { (empty_facts(), acc) }
}

/// Return `true` if control flow cannot fall off the end of `stmts`.
pub fn block_terminates(stmts: &[Stmt], exhausted_matches: &HashSet<NodeId>) -> bool
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::Return { .. } | StmtKind::Raise { .. } | StmtKind::Break | StmtKind::Continue =>
            {
                return true;
            }
            StmtKind::If { body, orelse, .. } =>
            {
                if !orelse.is_empty()
                    && block_terminates(body, exhausted_matches)
                    && block_terminates(orelse, exhausted_matches)
                {
                    return true;
                }
            }
            StmtKind::Try { body, handlers, finalbody } =>
            {
                if !finalbody.is_empty() && block_terminates(finalbody, exhausted_matches)
                {
                    return true;
                }
                if block_terminates(body, exhausted_matches)
                    && !handlers.is_empty()
                    && handlers.iter().all(|h| block_terminates(&h.body, exhausted_matches))
                {
                    return true;
                }
            }
            StmtKind::Match { cases, .. } =>
            {
                let has_catchall = cases.iter().any(|c|
                {
                    c.guard.is_none() && matches!(&c.pattern.kind, PatternKind::MatchAs { pattern: None, .. })
                });
                if !cases.is_empty()
                    && (exhausted_matches.contains(&stmt.id) || has_catchall)
                    && cases.iter().all(|c| block_terminates(&c.body, exhausted_matches))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
