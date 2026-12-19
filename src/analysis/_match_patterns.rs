//! Core pattern analysis dispatch for Tython `match` statements.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_match_map::{match_class, match_mapping};
use crate::analysis::_match_seq::{match_sequence, merge_bindings, union_members, MatchResult};
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::filter_type;
use crate::syntax::ast::{Expr, ExprKind, Pattern, PatternKind, SingletonVal, UnaryOp};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

/// Return `true` if unguarded `pat` matches every runtime `int` value.
pub(crate) fn covers_all_int(pat: &Pattern, ctx: &CheckContext) -> bool
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern: None, .. } => true,
        PatternKind::MatchAs { pattern: Some(p), .. } => covers_all_int(p, ctx),
        PatternKind::MatchOr(ps) => ps.iter().any(|p| covers_all_int(p, ctx)),
        PatternKind::MatchClass { cls, patterns, kwd_attrs, .. } if patterns.is_empty() && kwd_attrs.is_empty() =>
        {
            resolve_type_expr(cls, ctx).is_some_and(|t|
            {
                matches!(t, TType::Primitive(Primitive::Int) | TType::Unknown)
                    || matches!(&t, TType::Class(c) if c.name == "object")
            })
        }
        _ => false,
    }
}

/// Remove `TType::int()` from `rem` when `int` was already exhaustively covered (`#30`).
pub(crate) fn strip_covered_int(rem: TType, env: &TypeEnv) -> TType
{
    let members = union_members(&rem, env);
    let kept: Vec<TType> = members.into_iter().filter(|m| !matches!(m, TType::Primitive(Primitive::Int))).collect();
    make_union(kept)
}

/// Analyze `pat` against `target`, returning matched, remaining, bindings, and `dict_keys`.
pub(crate) fn analyze_pattern(pat: &Pattern, target: &TType, ctx: &mut CheckContext) -> MatchResult
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern: None, name } =>
        {
            let binds = name.as_ref().map(|n| HashMap::from([(n.clone(), target.clone())])).unwrap_or_default();
            MatchResult { matched: target.clone(), remaining: TType::Never, bindings: binds, dict_keys: BTreeSet::new() }
        }
        PatternKind::MatchAs { pattern: Some(inner), name } =>
        {
            let sub = analyze_pattern(inner, target, ctx);
            let mut binds = sub.bindings;
            if let Some(n) = name { binds.insert(n.clone(), sub.matched.clone()); }
            MatchResult { matched: sub.matched, remaining: sub.remaining, bindings: binds, dict_keys: sub.dict_keys }
        }
        PatternKind::MatchSingleton(val) => match_singleton(*val, target, &ctx.type_env),
        PatternKind::MatchValue(expr) => match_value(expr, target, ctx),
        PatternKind::MatchOr(patterns) => match_or(patterns, target, ctx),
        PatternKind::MatchClass { cls, patterns, kwd_attrs, kwd_patterns } =>
        {
            match_class(cls, patterns, kwd_attrs, kwd_patterns, target, ctx, analyze_pattern)
        }
        PatternKind::MatchSequence(pats) => match_sequence(pats, target, ctx, analyze_pattern),
        PatternKind::MatchMapping { keys, patterns, rest } =>
        {
            match_mapping(keys, patterns, rest.as_deref(), target, ctx, analyze_pattern)
        }
        PatternKind::MatchStar(_) =>
        {
            MatchResult { matched: target.clone(), remaining: target.clone(), bindings: HashMap::new(), dict_keys: BTreeSet::new() }
        }
    }
}

fn match_singleton(val: SingletonVal, target: &TType, env: &TypeEnv) -> MatchResult
{
    let (mut matched, mut rem) = (Vec::new(), Vec::new());
    for m in union_members(target, env)
    {
        match val
        {
            SingletonVal::None =>
            {
                if matches!(m, TType::Primitive(Primitive::None)) { matched.push(TType::none()); }
                else if matches!(m, TType::Unknown) { matched.push(TType::none()); rem.push(m); }
                else { rem.push(m); }
            }
            SingletonVal::Bool(b) =>
            {
                let lit = TType::Literal(LiteralVal::Bool(b));
                if matches!(m, TType::Primitive(Primitive::Bool)) { matched.push(lit); rem.push(TType::Literal(LiteralVal::Bool(!b))); }
                else if let TType::Literal(LiteralVal::Bool(mb)) = m { if mb == b { matched.push(lit); } else { rem.push(m); } }
                else if matches!(m, TType::Unknown) { matched.push(lit); rem.push(m); }
                else { rem.push(m); }
            }
        }
    }
    MatchResult { matched: make_union(matched), remaining: make_union(rem), bindings: HashMap::new(), dict_keys: BTreeSet::new() }
}

fn extract_literal(expr: &Expr) -> Option<Result<LiteralVal, ()>>
{
    match &expr.kind
    {
        ExprKind::Bool(b) => Some(Ok(LiteralVal::Bool(*b))),
        ExprKind::Int(n) => n.parse::<i128>().ok().map(|v| Ok(LiteralVal::Int(v))),
        ExprKind::Str(s) => Some(Ok(LiteralVal::Str(s.clone()))),
        ExprKind::Bytes(b) => Some(Ok(LiteralVal::Bytes(b.clone()))),
        ExprKind::Unary { op: UnaryOp::Neg, operand } => match &operand.kind
        {
            ExprKind::Int(n) => format!("-{n}").parse::<i128>().ok().map(|v| Ok(LiteralVal::Int(v))),
            _ => None,
        },
        _ => None,
    }
}

fn match_value(expr: &Expr, target: &TType, ctx: &mut CheckContext) -> MatchResult
{
    let Some(lit) = extract_literal(expr) else
    {
        let raw = check_expr(expr, ctx, None);
        let val_t = resolve_type(&raw, &ctx.type_env);
        return MatchResult
        {
            matched: filter_type(target, &val_t, &ctx.type_env, true),
            remaining: target.clone(),
            bindings: HashMap::new(),
            dict_keys: BTreeSet::new(),
        };
    };
    let Ok(lit_val) = lit else
    {
        let (mut matched, mut rem) = (Vec::new(), Vec::new());
        for m in union_members(target, &ctx.type_env)
        {
            if matches!(m, TType::Primitive(Primitive::Bytes) | TType::Unknown) { matched.push(TType::bytes()); }
            rem.push(m);
        }
        return MatchResult { matched: make_union(matched), remaining: make_union(rem), bindings: HashMap::new(), dict_keys: BTreeSet::new() };
    };
    if let LiteralVal::Bool(b) = lit_val { return match_singleton(SingletonVal::Bool(b), target, &ctx.type_env); }
    let lit_t = TType::Literal(lit_val.clone());
    let (mut matched, mut rem) = (Vec::new(), Vec::new());
    for m in union_members(target, &ctx.type_env)
    {
        let is_same = matches!(&m, TType::Literal(mv) if mv == &lit_val);
        let is_super = match &lit_val
        {
            LiteralVal::Int(_) => matches!(m, TType::Primitive(Primitive::Int | Primitive::Float) | TType::Unknown),
            LiteralVal::Str(_) => matches!(m, TType::Primitive(Primitive::Str) | TType::Unknown),
            LiteralVal::Bytes(_) => matches!(m, TType::Primitive(Primitive::Bytes) | TType::Unknown),
            LiteralVal::Bool(_) => false,
        };
        let is_float_int = matches!((&lit_val, &m), (LiteralVal::Int(_), TType::Primitive(Primitive::Float)));
        if is_same { matched.push(lit_t.clone()); }
        else if is_float_int { matched.push(TType::float()); rem.push(m); }
        else if is_super { matched.push(lit_t.clone()); rem.push(m); }
        else { rem.push(m); }
    }
    MatchResult { matched: make_union(matched), remaining: make_union(rem), bindings: HashMap::new(), dict_keys: BTreeSet::new() }
}

fn match_or(patterns: &[Pattern], target: &TType, ctx: &mut CheckContext) -> MatchResult
{
    crate::analysis::_scope_checks::check_or_pattern_names(patterns, ctx);
    let (mut m_parts, mut bind_list, mut key_sets) = (Vec::new(), Vec::new(), Vec::new());
    let mut cur_rem = target.clone();
    let mut int_cov = false;
    for p in patterns
    {
        let res_m = analyze_pattern(p, target, ctx);
        m_parts.push(res_m.matched);
        bind_list.push(res_m.bindings);
        key_sets.push(res_m.dict_keys);
        if covers_all_int(p, ctx) { int_cov = true; }
        cur_rem = analyze_pattern(p, &cur_rem, ctx).remaining;
        if int_cov { cur_rem = strip_covered_int(cur_rem, &ctx.type_env); }
    }
    let common_keys = key_sets.split_first()
        .map(|(first, rest)| first.iter().filter(|k| rest.iter().all(|s| s.contains(*k))).cloned().collect())
        .unwrap_or_default();
    MatchResult
    {
        matched: make_union(m_parts),
        remaining: cur_rem,
        bindings: merge_bindings(&bind_list),
        dict_keys: common_keys,
    }
}
