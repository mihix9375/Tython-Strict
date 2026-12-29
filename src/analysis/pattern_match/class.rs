//! Class pattern matching for Tython `match` statements (`#12`, `#30`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::builtins::{resolve_type_expr, strip_self};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::attr::inspect_class_attr;
use crate::analysis::expr::builtins_call::is_untyped_import;
use crate::analysis::narrowing::filter_type;
use crate::analysis::pattern_match::types::{merge_bindings, MatchResult, PatternFn};
use crate::analysis::type_subst::{collect_class_members, find_private_owner, mro_order};
use crate::syntax::ast::{Expr, ExprKind, Pattern};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::typesys::{make_union, Primitive, TType};

fn check_pattern_attr_privacy(cls_t: &TType, attr: &str, span: Span, ctx: &mut CheckContext)
{
    if let Some((ow_id, ow_name)) = find_private_owner(cls_t, attr, &ctx.type_env)
    {
        if ctx.in_class.as_deref() != Some(ow_id.as_str())
        {
            ctx.span_error(span, "TY211", format!("Member '{attr}' is private to class '{ow_name}'"));
            return;
        }
    }
    if let (_, Some((ow_id, ow_name, prop))) = inspect_class_attr(cls_t, attr, &ctx.type_env, &mut BTreeSet::new())
    {
        if prop.is_private && ctx.in_class.as_deref() != Some(ow_id.as_str())
        {
            ctx.span_error(span, "TY211", format!("Member '{attr}' is private to class '{ow_name}'"));
        }
    }
}

/// Match a class pattern (e.g. `int()`, `float()`, `MyClass(x, y=z)`).
pub(crate) fn match_class(
    cls_expr: &Expr, patterns: &[Pattern], kwd_attrs: &[String], kwd_patterns: &[Pattern],
    target: &TType, ctx: &mut CheckContext, analyze: PatternFn,
) -> MatchResult
{
    let Some(cls_t) = resolve_type_expr(cls_expr, ctx) else
    {
        let is_err = matches!(&cls_expr.kind, ExprKind::Name(id) if ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| matches!(s.ty, TType::Error)));
        if !is_untyped_import(cls_expr, ctx) && !is_err
        {
            ctx.expr_error(cls_expr, "TY204", "Invalid class pattern; expected a runtime class");
        }
        return MatchResult::no_match(target.clone());
    };
    let is_obj_pat = matches!(cls_t, TType::Unknown) && matches!(&cls_expr.kind, ExprKind::Name(n) if n == "object");
    let checkable = match &cls_t
    {
        TType::Class(_) => true,
        t if crate::types::_union_base::is_class_union(t, &ctx.type_env) => true,
        TType::Unknown if is_obj_pat => true,
        TType::Primitive(p) => *p != Primitive::None,
        TType::List(e) | TType::Set(e) => matches!(**e, TType::Unknown),
        TType::Dict(k, v) => matches!(**k, TType::Unknown) && matches!(**v, TType::Unknown),
        TType::Tuple { elems, variadic: true } => elems.len() == 1 && matches!(elems[0], TType::Unknown),
        _ => false,
    };
    if !checkable
    {
        ctx.expr_error(cls_expr, "TY204", format!("Type '{}' cannot be used as a runtime class pattern", format_type(&cls_t)));
        return MatchResult::no_match(target.clone());
    }
    let matched = filter_type(target, &cls_t, &ctx.type_env, true);
    if patterns.is_empty() && kwd_patterns.is_empty()
    {
        return MatchResult { matched, remaining: filter_type(target, &cls_t, &ctx.type_env, false), bindings: HashMap::new(), dict_keys: BTreeSet::new() };
    }
    let mut all_exh = true;
    let mut bind_list = Vec::new();
    let is_cls_like = matches!(&cls_t, TType::Class(_)) || crate::types::_union_base::is_class_union(&cls_t, &ctx.type_env);
    if is_cls_like
    {
        let cls_name = match &cls_t { TType::Class(c) => c.name.as_str(), TType::Union(ms) => match &ms[0] { TType::Class(c) => c.name.as_str(), _ => "" }, _ => "" };
        let match_args_of = |t: &TType| mro_order(t, &ctx.type_env, true).into_iter().rev().find_map(|n| match n { TType::Class(c) => c.match_args, _ => None });
        let match_args: Option<Vec<String>> = match &cls_t
        {
            TType::Union(ms) =>
            {
                let first = match_args_of(&ms[0]);
                if first.is_some() && ms[1..].iter().all(|m| match_args_of(m) == first) { first } else { None }
            }
            _ => match_args_of(&cls_t),
        };
        let (attrs, methods) = collect_class_members(&cls_t, &ctx.type_env);
        if !patterns.is_empty() && match_args.is_none()
        {
            ctx.expr_error(cls_expr, "TY204", format!("Class '{cls_name}' defines no '__match_args__' for positional patterns"));
            all_exh = false;
        }
        let pos_names = match_args.unwrap_or_default();
        if !patterns.is_empty() && patterns.len() > pos_names.len()
        {
            ctx.expr_error(cls_expr, "TY204", format!("Class '{cls_name}' accepts at most {} positional pattern(s), got {}", pos_names.len(), patterns.len()));
            all_exh = false;
        }
        for (idx, sub_p) in patterns.iter().enumerate()
        {
            let ft = if let Some(attr_name) = pos_names.get(idx)
            {
                check_pattern_attr_privacy(&cls_t, attr_name, sub_p.span, ctx);
                attrs.get(attr_name).map(|a| if a.required { a.ty.clone() } else { make_union(vec![a.ty.clone(), TType::none()]) }).unwrap_or(TType::Unknown)
            }
            else { all_exh = false; TType::Unknown };
            let sr = analyze(sub_p, &ft, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
        for (attr, sub_p) in kwd_attrs.iter().zip(kwd_patterns.iter())
        {
            check_pattern_attr_privacy(&cls_t, attr, sub_p.span, ctx);
            let prop_ty = inspect_class_attr(&cls_t, attr, &ctx.type_env, &mut BTreeSet::new()).1.map(|(_, _, p)| p.ty);
            let ft = if let Some(a) = attrs.get(attr)
            {
                if a.required { a.ty.clone() } else { make_union(vec![a.ty.clone(), TType::none()]) }
            }
            else if let Some(pt) = prop_ty { pt }
            else if let Some(m) = methods.get(attr) { TType::Func(strip_self(m)) }
            else { ctx.span_error(sub_p.span, "TY204", format!("Class '{cls_name}' has no attribute '{attr}'")); all_exh = false; TType::Never };
            let sr = analyze(sub_p, &ft, ctx);
            bind_list.push(sr.bindings);
            all_exh = all_exh && matches!(sr.remaining, TType::Never);
        }
    }
    else if is_obj_pat
    {
        if !patterns.is_empty() { ctx.expr_error(cls_expr, "TY204", "Class 'object' accepts no positional patterns"); all_exh = false; }
        for sub_p in kwd_patterns { bind_list.push(analyze(sub_p, &TType::Unknown, ctx).bindings); all_exh = false; }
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
