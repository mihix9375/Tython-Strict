//! Mapping pattern matching for Tython `match` statements.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_match_seq::{merge_bindings, union_members, MatchResult, PatternFn};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::canonical_key;
use crate::syntax::ast::{Expr, ExprKind, Pattern, UnaryOp};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, FieldSpec, TType, TypedDictShape};

pub(crate) use crate::analysis::_match_class::match_class;

fn is_const_literal(expr: &Expr) -> bool
{
    match &expr.kind
    {
        ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_)
        | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::NoneLit => true,
        ExprKind::Unary { op: UnaryOp::Neg, operand } => matches!(operand.kind, ExprKind::Int(_) | ExprKind::Float(_)),
        _ => false,
    }
}

/// Match mapping patterns against `TypedDictShape` unions, `Dict`, and `unknown`.
pub(crate) fn match_mapping(
    keys: &[Expr],
    patterns: &[Pattern],
    rest: Option<&str>,
    target: &TType,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> MatchResult
{
    let g_keys: BTreeSet<String> = keys.iter().filter_map(canonical_key).collect();
    let mut key_strs: Vec<Option<String>> = Vec::with_capacity(keys.len());
    for ke in keys
    {
        if let ExprKind::Str(s) = &ke.kind { key_strs.push(Some(s.clone())); }
        else
        {
            if !is_const_literal(ke) { check_expr(ke, ctx, None); }
            key_strs.push(None);
        }
    }
    let mut matched = Vec::new();
    let mut rem = Vec::new();
    let mut bind_list = Vec::new();
    for m in union_members(target, &ctx.type_env)
    {
        match &m
        {
            TType::TypedDict(shape) =>
            {
                if let Some((rem_shape, binds)) = match_shape(shape, &key_strs, patterns, rest, ctx, analyze)
                {
                    matched.push(m.clone());
                    bind_list.push(binds);
                    if let Some(rs) = rem_shape { rem.push(TType::TypedDict(rs)); }
                }
                else { rem.push(m); }
            }
            TType::Dict(_, dv) =>
            {
                let vt = resolve_type(dv, &ctx.type_env);
                let (binds, ok) = match_open_dict(patterns, rest, &vt, Some(&m), ctx, analyze);
                if ok { matched.push(m.clone()); bind_list.push(binds); }
                rem.push(m);
            }
            TType::Unknown =>
            {
                let (binds, ok) = match_open_dict(patterns, rest, &TType::Unknown, None, ctx, analyze);
                if ok
                {
                    matched.push(TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown)));
                    bind_list.push(binds);
                }
                rem.push(m);
            }
            _ => rem.push(m),
        }
    }
    MatchResult
    {
        matched: make_union(matched),
        remaining: make_union(rem),
        bindings: merge_bindings(&bind_list),
        dict_keys: g_keys,
    }
}

fn match_open_dict(
    pats: &[Pattern],
    rest: Option<&str>,
    vt: &TType,
    dict_m: Option<&TType>,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> (HashMap<String, TType>, bool)
{
    let mut binds = HashMap::new();
    for vp in pats
    {
        let sr = analyze(vp, vt, ctx);
        if matches!(sr.matched, TType::Never) && dict_m.is_some() { return (HashMap::new(), false); }
        binds.extend(sr.bindings);
    }
    if let Some(r_name) = rest
    {
        let r_ty = dict_m.cloned().unwrap_or_else(|| TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown)));
        binds.insert(r_name.to_string(), r_ty);
    }
    (binds, true)
}

fn match_shape(
    shape: &TypedDictShape,
    key_strs: &[Option<String>],
    val_pats: &[Pattern],
    rest: Option<&str>,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> Option<(Option<TypedDictShape>, HashMap<String, TType>)>
{
    let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut binds = HashMap::new();
    let mut has_optional = false;
    let mut partial: Vec<(String, TType)> = Vec::new();
    for (k_opt, vp) in key_strs.iter().zip(val_pats.iter())
    {
        let k_str = k_opt.as_deref()?;
        let spec = f_map.get(k_str)?;
        let field_ty = resolve_type(&spec.ty, &ctx.type_env);
        let sr = analyze(vp, &field_ty, ctx);
        if matches!(sr.matched, TType::Never) { return None; }
        binds.extend(sr.bindings);
        if !spec.required { has_optional = true; }
        else if !matches!(sr.remaining, TType::Never) { partial.push((k_str.to_string(), sr.remaining)); }
    }
    if let Some(r_name) = rest
    {
        let used: BTreeSet<&str> = key_strs.iter().filter_map(|k| k.as_deref()).collect();
        let rest_ts: Vec<TType> = shape.fields.iter()
            .filter(|f| !used.contains(f.name.as_str()))
            .map(|f| resolve_type(&f.ty, &ctx.type_env))
            .collect();
        let val_t = if rest_ts.is_empty() { TType::Unknown } else { make_union(rest_ts) };
        binds.insert(r_name.to_string(), TType::Dict(Box::new(TType::str()), Box::new(val_t)));
    }
    if has_optional || partial.len() >= 2 { return Some((Some(shape.clone()), binds)); }
    if partial.len() == 1
    {
        let (p_key, p_rem) = partial.remove(0);
        let new_fields = shape.fields.iter().map(|f|
        {
            if f.name == p_key { FieldSpec::new(f.name.clone(), p_rem.clone(), f.required, f.is_private) }
            else { f.clone() }
        }).collect();
        return Some((Some(TypedDictShape { name: None, fields: new_fields }), binds));
    }
    Some((None, binds))
}
