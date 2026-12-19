//! Sequence pattern matching and shared pattern types for Tython.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Pattern, PatternKind};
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

/// Match sequence patterns against tuples, lists, and `unknown`.
pub(crate) fn match_sequence(
    pats: &[Pattern],
    target: &TType,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> MatchResult
{
    let mut matched = Vec::new();
    let mut rem = Vec::new();
    let mut bind_list = Vec::new();
    let star_i = pats.iter().position(|p| matches!(p.kind, PatternKind::MatchStar(_)));
    for m in union_members(target, &ctx.type_env)
    {
        match &m
        {
            TType::Tuple { elems, variadic: false } =>
            {
                if let Some((ok_exh, binds)) = match_fixed_tuple(pats, star_i, elems, ctx, analyze)
                {
                    matched.push(m.clone());
                    bind_list.push(binds);
                    if !ok_exh { rem.push(m); }
                }
                else { rem.push(m); }
            }
            TType::Tuple { .. } | TType::List(_) | TType::Sequence(_) | TType::Range | TType::Unknown =>
            {
                let et = seq_elem_type(&m);
                let (binds, ok) = match_var_seq(pats, &et, ctx, analyze);
                if ok
                {
                    let m_ty = if matches!(m, TType::Unknown) { TType::List(Box::new(TType::Unknown)) } else { m.clone() };
                    matched.push(m_ty);
                    bind_list.push(binds);
                }
                let is_wild = pats.len() == 1
                    && matches!(pats[0].kind, PatternKind::MatchStar(_))
                    && !matches!(m, TType::Unknown);
                if !(ok && is_wild) { rem.push(m); }
            }
            _ => rem.push(m),
        }
    }
    MatchResult
    {
        matched: make_union(matched),
        remaining: make_union(rem),
        bindings: merge_bindings(&bind_list),
        dict_keys: BTreeSet::new(),
    }
}

fn seq_elem_type(ty: &TType) -> TType
{
    match ty
    {
        TType::List(e) | TType::Sequence(e) => (**e).clone(),
        TType::Range => TType::int(),
        TType::Tuple { elems, .. } => elems.first().cloned().unwrap_or(TType::Unknown),
        _ => TType::Unknown,
    }
}

fn match_var_seq(
    pats: &[Pattern],
    et: &TType,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> (HashMap<String, TType>, bool)
{
    let mut binds = HashMap::new();
    for sub in pats
    {
        if let PatternKind::MatchStar(name) = &sub.kind
        {
            if let Some(n) = name { binds.insert(n.clone(), TType::List(Box::new(et.clone()))); }
        }
        else
        {
            let sr = analyze(sub, et, ctx);
            if matches!(sr.matched, TType::Never) { return (HashMap::new(), false); }
            binds.extend(sr.bindings);
        }
    }
    (binds, true)
}

fn match_fixed_tuple(
    pats: &[Pattern],
    star_i: Option<usize>,
    elems: &[TType],
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> Option<(bool, HashMap<String, TType>)>
{
    let (pairs, mid): (Vec<(&Pattern, &TType)>, &[TType]) = if let Some(si) = star_i
    {
        let min_len = pats.len() - 1;
        if elems.len() < min_len { return None; }
        let mid_end = elems.len() - (min_len - si);
        let mut ps: Vec<(&Pattern, &TType)> = pats[..si].iter().zip(elems[..si].iter()).collect();
        ps.extend(pats[si + 1..].iter().zip(elems[mid_end..].iter()));
        (ps, &elems[si..mid_end])
    }
    else
    {
        if pats.len() != elems.len() { return None; }
        (pats.iter().zip(elems.iter()).collect(), &[])
    };
    let mut binds = HashMap::new();
    let mut all_exh = true;
    for (sub, et) in pairs
    {
        let sr = analyze(sub, et, ctx);
        if matches!(sr.matched, TType::Never) { return None; }
        binds.extend(sr.bindings);
        all_exh = all_exh && matches!(sr.remaining, TType::Never);
    }
    if let Some(si) = star_i
    {
        if let PatternKind::MatchStar(Some(name)) = &pats[si].kind
        {
            let mid_t = if mid.is_empty() { TType::Never } else { make_union(mid.to_vec()) };
            binds.insert(name.clone(), TType::List(Box::new(mid_t)));
        }
    }
    Some((all_exh, binds))
}
