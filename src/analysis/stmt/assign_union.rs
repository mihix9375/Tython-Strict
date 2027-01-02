//! Multi-target attribute, property, and subscript write checks for unions and union-base classes (`#275`, `#276`).

use std::collections::BTreeSet;

use crate::analysis::builtins::resolve_attribute;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::attr::inspect_class_attr;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::{check_aug_dunder, check_setitem_dunder};
use crate::analysis::expr::guard::report_type_mismatch;
use crate::analysis::expr::ops::check_bin_op;
use crate::analysis::stmt::assign_sub::{aug_binop, check_slot_and_key, record_dict_key};
use crate::syntax::ast::{Expr, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::_union_base::expand_union_base_classes;
use crate::types::format::{format_type, format_type_pair};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::TType;

/// Flatten a `TType` into all concrete union / union-base targets that a write must satisfy.
pub(crate) fn expand_write_targets(ty: &TType, env: &TypeEnv) -> Vec<TType>
{
    let mut out = Vec::new();
    expand_rec(ty, env, &mut out);
    out
}

fn expand_rec(ty: &TType, env: &TypeEnv, out: &mut Vec<TType>)
{
    let res = resolve_type(ty, env);
    match &res
    {
        TType::Union(ms) => for m in ms { expand_rec(m, env, out); },
        TType::Class(c) => match expand_union_base_classes(c, env)
        {
            Some(vars) => for v in vars { out.push(TType::Class(v)); },
            None => out.push(res),
        },
        _ => out.push(res),
    }
}

/// Remove duplicate diagnostics emitted after `mark`.
pub(crate) fn dedup_diags_since(mark: usize, ctx: &mut CheckContext)
{
    if ctx.diagnostics.len() <= mark { return; }
    let tail = ctx.diagnostics.split_off(mark);
    for d in tail { if !ctx.diagnostics[mark..].contains(&d) { ctx.diagnostics.push(d); } }
}

/// Validate attribute/property write (or augmented write) against every concrete target variant.
pub(super) fn check_union_attr_write(
    targets: &[TType], target: &Expr, attr: &str,
    rhs: Result<&Expr, (&TType, &Expr)>, op: Option<&str>, ctx: &mut CheckContext,
)
{
    let (raw_vt, span_e) = match rhs
    {
        Ok(v) => (check_expr(v, ctx, None), v),
        Err((t, e)) => (t.clone(), e),
    };
    let mark = ctx.diagnostics.len();
    for t in targets
    {
        let (frozen, prop_opt) = inspect_class_attr(t, attr, &ctx.type_env, &mut BTreeSet::new());
        if frozen
        {
            ctx.expr_error(target, "TY204", format!("Cannot assign to field '{attr}' of frozen dataclass"));
            continue;
        }
        let (read_t, dst_t, label) = if let Some((ow_id, ow_name, prop)) = prop_opt
        {
            if prop.is_private && ctx.in_class.as_deref() != Some(ow_id.as_str())
            {
                ctx.expr_error(target, "TY211", format!("Member '{attr}' is private to class '{ow_name}'"));
            }
            if !prop.has_setter
            {
                ctx.expr_error(target, "TY204", format!("Property '{attr}' has no setter"));
                continue;
            }
            let st = prop.setter_ty.clone().unwrap_or_else(|| prop.ty.clone());
            crate::analysis::effects::invalidate_member(t, attr, ctx);
            (prop.ty, st, format!("Property '{attr}'"))
        }
        else
        {
            let at = resolve_attribute(t, attr, target, ctx);
            if matches!(at, TType::Never) { continue; }
            if matches!(t, TType::Class(_)) && crate::analysis::type_subst::collect_class_bundle(t, &ctx.type_env).attrs.get(attr).is_some_and(|f| f.is_class_var) { ctx.expr_error(target, "TY204", format!("Cannot assign to ClassVar '{attr}' via instance")); continue; }
            (at.clone(), at, format!("Attribute '{attr}'"))
        };
        let vt = match op
        {
            Some(op_s) => aug_binop(op_s).map(|b|
            {
                check_aug_dunder(b, &read_t, &raw_vt, target, ctx)
                    .unwrap_or_else(|| check_bin_op(b, &read_t, &raw_vt, span_e, target, ctx))
            }).unwrap_or(TType::Unknown),
            None => raw_vt.clone(),
        };
        if !is_assignable(&vt, &dst_t, &ctx.type_env)
        {
            let (_, sb) = format_type_pair(&vt, &dst_t, &ctx.type_env, &ctx.filename);
            report_type_mismatch(span_e, &vt, &dst_t, format!("{label} expects '{sb}'"), ctx);
        }
    }
    dedup_diags_since(mark, ctx);
}

/// Validate `del obj.attr` against every concrete target variant.
pub(super) fn check_union_del_attr(targets: &[TType], target: &Expr, attr: &str, ctx: &mut CheckContext)
{
    let mark = ctx.diagnostics.len();
    for t in targets
    {
        let (frz, prop) = inspect_class_attr(t, attr, &ctx.type_env, &mut BTreeSet::new());
        if frz { ctx.expr_error(target, "TY204", format!("Cannot delete field '{attr}' of frozen dataclass")); }
        else { resolve_attribute(t, attr, target, ctx); if prop.is_some() { crate::analysis::effects::invalidate_member(t, attr, ctx); } }
    }
    dedup_diags_since(mark, ctx);
}

/// Validate subscript write (or augmented write) against every concrete container variant.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_union_subscript_write(
    targets: &[TType], target: &Expr, container: &Expr, slice: &SubscriptSlice,
    idx_expr: &Expr, idx_t: &TType, val_t: &TType, err_expr: &Expr,
    op: Option<&str>, stmt_span: Span, ctx: &mut CheckContext,
)
{
    let mark = ctx.diagnostics.len();
    let mut all_dict = !targets.is_empty();
    for t in targets
    {
        if !matches!(t, TType::Dict(_, _) | TType::TypedDict(_)) { all_dict = false; }
        let eff_vt = match op
        {
            Some(op_s) =>
            {
                let read_t = crate::analysis::expr::subscript::check_subscript_on_type(t, target, slice, ctx);
                aug_binop(op_s).map(|b| check_aug_dunder(b, &read_t, val_t, target, ctx).unwrap_or_else(|| check_bin_op(b, &read_t, val_t, err_expr, target, ctx))).unwrap_or(TType::Unknown)
            }
            None => val_t.clone(),
        };
        if matches!(t, TType::Class(_) | TType::Interface(_))
        {
            if !check_setitem_dunder(t, idx_t, &eff_vt, target, ctx)
            {
                ctx.span_error(stmt_span, "TY204", format!("Type '{}' is immutable", format_type(t)));
            }
            continue;
        }
        if let Some(ev) = check_slot_and_key(t, idx_expr, Some(idx_t), stmt_span, ctx)
        {
            if !is_assignable(&eff_vt, &ev, &ctx.type_env)
            {
                let (sa, sb) = format_type_pair(&eff_vt, &ev, &ctx.type_env, &ctx.filename);
                report_type_mismatch(err_expr, &eff_vt, &ev, format!("Subscript expects '{sb}', got '{sa}'"), ctx);
            }
        }
    }
    if all_dict
    {
        crate::analysis::effects::invalidate_nested_dunders(idx_t, &["__hash__", "__eq__"], ctx);
        record_dict_key(container, idx_expr, ctx);
    }
    dedup_diags_since(mark, ctx);
}

/// Validate slice assignment `xs[a:b] = rhs` for `list` and custom classes (`#281`).
#[allow(clippy::too_many_arguments)]
pub(super) fn check_slice_assign(
    cont_t: &TType, lower: Option<&Expr>, upper: Option<&Expr>, step: Option<&Expr>,
    vt: &TType, target: &Expr, val_expr: &Expr, stmt_span: Span, ctx: &mut CheckContext,
)
{
    let bt = crate::types::typesys::make_union(vec![TType::int(), TType::none()]);
    for p in [lower, upper, step].into_iter().flatten()
    {
        let pt = check_expr(p, ctx, Some(&bt));
        if !is_assignable(&pt, &bt, &ctx.type_env) { ctx.expr_error(p, "TY204", "Slice bound must be int or None"); }
    }
    match cont_t
    {
        TType::List(elem) =>
        {
            let rhs_e = crate::analysis::expr::builtins_call::iter_elem_type(vt, val_expr, ctx);
            if !is_assignable(&rhs_e, elem, &ctx.type_env) { ctx.expr_error(val_expr, "TY204", format!("Slice expects iterable of '{}', got '{}'", format_type(elem), format_type(&rhs_e))); }
        }
        TType::Class(_) | TType::Interface(_) =>
        {
            if !check_setitem_dunder(cont_t, &crate::analysis::builtins_types::slice_class_type(), vt, target, ctx)
            { ctx.span_error(stmt_span, "TY204", format!("Type '{}' is immutable", format_type(cont_t))); }
        }
        _ => ctx.span_error(stmt_span, "TY204", "Slice assignment is not supported"),
    }
}
