//! Class pattern matching for Tython `match` statements (`#12`, `#30`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_assign_sub::inspect_class_attr;
use crate::analysis::_match_seq::{merge_bindings, MatchResult, PatternFn};
use crate::analysis::builtins::{resolve_type_expr, strip_self};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::filter_type;
use crate::analysis::type_subst::{collect_class_members, find_private_owner};
use crate::syntax::ast::{Expr, Pattern};
use crate::syntax::token::Span;
use crate::types::typesys::{make_union, TType};

fn check_pattern_attr_privacy(cls_t: &TType, attr: &str, span: Span, ctx: &mut CheckContext)
{
    if let Some(owner) = find_private_owner(cls_t, attr, &ctx.type_env)
    {
        if ctx.in_class.as_deref() != Some(owner.as_str())
        {
            ctx.span_error(span, "TY211", format!("Member '{attr}' is private to class '{owner}'"));
            return;
        }
    }
    if let (_, Some((owner, prop))) = inspect_class_attr(cls_t, attr, &ctx.type_env, &mut BTreeSet::new())
    {
        if prop.is_private && ctx.in_class.as_deref() != Some(owner.as_str())
        {
            ctx.span_error(span, "TY211", format!("Member '{attr}' is private to class '{owner}'"));
        }
    }
}

/// Match a class pattern (e.g. `int()`, `float()`, `MyClass(x, y=z)`).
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
        let pos_fields: Vec<(String, TType)> = ctx.dataclass_params.get(&cls.name)
            .map(|ps| ps.iter().map(|p| (p.name.clone(), p.ty.clone())).collect())
            .unwrap_or_else(|| cls.attrs.iter().map(|a| (a.name.clone(), a.ty.clone())).collect());
        let (attrs, methods) = collect_class_members(&cls_t, &ctx.type_env);
        for (idx, sub_p) in patterns.iter().enumerate()
        {
            let ft = if let Some((attr_name, ty)) = pos_fields.get(idx)
            {
                check_pattern_attr_privacy(&cls_t, attr_name, sub_p.span, ctx);
                ty.clone()
            }
            else
            {
                all_exh = false;
                TType::Unknown
            };
            let sr = analyze(sub_p, &ft, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
        for (attr, sub_p) in kwd_attrs.iter().zip(kwd_patterns.iter())
        {
            check_pattern_attr_privacy(&cls_t, attr, sub_p.span, ctx);
            let prop_ty = inspect_class_attr(&cls_t, attr, &ctx.type_env, &mut BTreeSet::new()).1.map(|(_, p)| p.ty);
            let ft = if let Some(a) = attrs.get(attr)
            {
                if a.required { a.ty.clone() } else { make_union(vec![a.ty.clone(), TType::none()]) }
            }
            else if let Some(pt) = prop_ty { pt }
            else if let Some(m) = methods.get(attr) { TType::Func(strip_self(m)) }
            else
            {
                ctx.span_error(sub_p.span, "TY204", format!("Class '{}' has no attribute '{attr}'", cls.name));
                all_exh = false;
                TType::Never
            };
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
