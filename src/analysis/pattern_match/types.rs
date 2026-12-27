//! Shared pattern matching types and union/binding helpers.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::Pattern;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, TType};

/// Result of matching a pattern against a target type.
#[derive(Debug, Clone)]
pub(crate) struct MatchResult
{
    pub matched: TType,
    pub remaining: TType,
    pub bindings: HashMap<String, TType>,
    pub dict_keys: BTreeSet<String>,
}

impl MatchResult
{
    pub fn no_match(target: TType) -> Self
    {
        Self { matched: TType::Never, remaining: target, bindings: HashMap::new(), dict_keys: BTreeSet::new() }
    }
}

pub(crate) type PatternFn = fn(&Pattern, &TType, &mut CheckContext) -> MatchResult;

/// Flatten resolved union members, omitting `TType::Never`.
pub(crate) fn union_members(ty: &TType, env: &TypeEnv) -> Vec<TType>
{
    let res = resolve_type(ty, env);
    match res
    {
        TType::Never => Vec::new(),
        TType::Union(ms) => ms.into_iter().flat_map(|m| union_members(&m, env)).collect(),
        other => vec![other],
    }
}

/// Merge variable bindings from multiple branches or patterns using unions.
pub(crate) fn merge_bindings(dicts: &[HashMap<String, TType>]) -> HashMap<String, TType>
{
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for d in dicts { keys.extend(d.keys().cloned()); }
    let mut out = HashMap::new();
    for k in keys
    {
        let ts: Vec<TType> = dicts.iter().filter_map(|d| d.get(&k).cloned()).collect();
        out.insert(k, make_union(ts));
    }
    out
}
