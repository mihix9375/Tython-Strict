//! Class pattern matching for Tython `match` statements.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_match_seq::{merge_bindings, MatchResult, PatternFn};
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::filter_type;
use crate::analysis::type_subst::collect_class_members;
use crate::syntax::ast::{Expr, Pattern};
use crate::types::typesys::TType;

/// Match a class pattern (e.g. `int()`, `MyClass(x, y=z)`).
pub(crate) fn match_class(
    cls_expr: &Expr,
    patterns: &[Pattern],
    kwd_attrs: &[String],
    kwd_patterns: &[Pattern],
    target: &TType,
    ctx: &mut CheckContext,
    analyze: PatternFn,
) -> MatchResult
{
    let Some(cls_t) = resolve_type_expr(cls_expr, ctx) else
    {
        check_expr(cls_expr, ctx, None);
        return MatchResult::no_match(target.clone());
    };
    let matched = filter_type(target, &cls_t, &ctx.type_env, true);
    if patterns.is_empty() && kwd_patterns.is_empty()
    {
        return MatchResult
        {
            matched,
            remaining: filter_type(target, &cls_t, &ctx.type_env, false),
            bindings: HashMap::new(),
            dict_keys: BTreeSet::new(),
        };
    }
    let mut all_exh = true;
    let mut bind_list = Vec::new();
    if let TType::Class(ref cls) = cls_t
    {
        let pos_ts: Vec<TType> = ctx.dataclass_params.get(&cls.name)
            .map(|ps| ps.iter().map(|p| p.ty.clone()).collect())
            .unwrap_or_else(|| cls.attrs.iter().map(|a| a.ty.clone()).collect());
        let (attrs, methods) = collect_class_members(&cls_t, &ctx.type_env);
        for (idx, sub_p) in patterns.iter().enumerate()
        {
            let ft = pos_ts.get(idx).cloned().unwrap_or(TType::Unknown);
            let sr = analyze(sub_p, &ft, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
        for (attr, sub_p) in kwd_attrs.iter().zip(kwd_patterns.iter())
        {
            let ft = attrs.get(attr).map(|a| a.ty.clone())
                .or_else(|| methods.get(attr).map(|m| (*m.ret).clone()))
                .unwrap_or(TType::Unknown);
            let sr = analyze(sub_p, &ft, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
    }
    else
    {
        let sub_t = if !matches!(matched, TType::Never) { matched.clone() } else { cls_t.clone() };
        for sub_p in patterns
        {
            let sr = analyze(sub_p, &sub_t, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
        if !kwd_patterns.is_empty() { all_exh = false; }
    }
    let remaining = if all_exh { filter_type(target, &cls_t, &ctx.type_env, false) } else { target.clone() };
    MatchResult { matched, remaining, bindings: merge_bindings(&bind_list), dict_keys: BTreeSet::new() }
}
