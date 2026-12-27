//! Sequence pattern matching for Tython `match` statements.

use std::collections::HashMap;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::pattern_match::types::{merge_bindings, union_members, MatchResult, PatternFn};
use crate::syntax::ast::{Pattern, PatternKind};
use crate::types::typesys::{make_union, TType};

/// Match sequence patterns against tuples, lists, and `unknown`.
pub(crate) fn match_sequence(
    pats: &[Pattern], target: &TType, ctx: &mut CheckContext, analyze: PatternFn,
) -> MatchResult
{
    let (mut matched, mut rem, mut bind_list) = (Vec::new(), Vec::new(), Vec::new());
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
                let is_wild = pats.len() == 1 && matches!(pats[0].kind, PatternKind::MatchStar(_)) && !matches!(m, TType::Unknown);
                if !(ok && is_wild) { rem.push(m); }
            }
            _ => rem.push(m),
        }
    }
    MatchResult { matched: make_union(matched), remaining: make_union(rem), bindings: merge_bindings(&bind_list), dict_keys: std::collections::BTreeSet::new() }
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

fn match_var_seq(pats: &[Pattern], et: &TType, ctx: &mut CheckContext, analyze: PatternFn) -> (HashMap<String, TType>, bool)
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
    pats: &[Pattern], star_i: Option<usize>, elems: &[TType], ctx: &mut CheckContext, analyze: PatternFn,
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
    let (mut binds, mut all_exh) = (HashMap::new(), true);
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
