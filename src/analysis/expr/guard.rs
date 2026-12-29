//! Unified usability guards rejecting `Never`, `Error`, `unknown`, and `None`, plus hints (`#272`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::modules::pyi::types::expr_chain;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::query::{contains_unknown, is_possibly_none, widen_literal};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Build a 1-line hint when a `None` failure stems from an un-narrowed attribute access (`#272`).
pub(crate) fn nullable_attr_hint(expr: &Expr, ctx: &CheckContext) -> Option<String>
{
    match &expr.kind
    {
        ExprKind::Attribute { attr, .. } =>
        {
            let chain = expr_chain(expr).unwrap_or_else(|| format!("<obj>.{attr}"));
            Some(format!("help: attributes are not narrowed across accesses; bind `const {attr} = {chain}` and check `{attr}` first"))
        }
        ExprKind::Unary { operand, .. } => nullable_attr_hint(operand, ctx),
        ExprKind::Binary { left, right, .. } =>
        {
            let is_none_e = |e: &Expr| ctx.expr_types.get(&e.id).is_some_and(|t| is_possibly_none(&resolve_type(t, &ctx.type_env)));
            if is_none_e(left) { nullable_attr_hint(left, ctx) }
            else if is_none_e(right) { nullable_attr_hint(right, ctx) }
            else { None }
        }
        ExprKind::Call { func, .. } => nullable_attr_hint(func, ctx),
        _ => None,
    }
}

/// Emit `TY204`, attaching a nullable-attribute narrowing hint when applicable.
pub(crate) fn report_type_mismatch(expr: &Expr, src: &TType, dst: &TType, msg: String, ctx: &mut CheckContext)
{
    if is_possibly_none(&resolve_type(src, &ctx.type_env)) && !is_possibly_none(&resolve_type(dst, &ctx.type_env))
    {
        if let Some(h) = nullable_attr_hint(expr, ctx)
        {
            ctx.span_error_hint(expr.span, "TY204", msg, h);
            return;
        }
    }
    ctx.expr_error(expr, "TY204", msg);
}

/// Validate that `ty` is usable (not `Never`/`Error`, contains no `unknown`, and is not possibly `None`).
pub(crate) fn require_usable(ty: &TType, expr: &Expr, desc: &str, ctx: &mut CheckContext) -> Option<TType>
{
    let res = resolve_type(ty, &ctx.type_env);
    if matches!(res, TType::Never | TType::Error) { return None; }
    if contains_unknown(&res, &ctx.type_env)
    {
        ctx.expr_error(expr, "TY205", format!("Cannot {desc} 'unknown' without narrowing"));
        return None;
    }
    if is_possibly_none(&res)
    {
        let msg = format!("Cannot {desc} possibly None '{}'", format_type(&res));
        if let Some(h) = nullable_attr_hint(expr, ctx) { ctx.span_error_hint(expr.span, "TY206", msg, h); }
        else { ctx.expr_error(expr, "TY206", msg); }
        return None;
    }
    Some(res)
}

/// Evaluate `expr` and validate usability via `require_usable`.
pub(crate) fn check_expr_usable(expr: &Expr, desc: &str, ctx: &mut CheckContext) -> Option<TType>
{
    let raw = check_expr(expr, ctx, None);
    require_usable(&raw, expr, desc, ctx)
}

/// Evaluate `expr`, resolve and widen literals, and validate usability via `require_usable`.
pub(crate) fn check_sub_usable(expr: &Expr, desc: &str, ctx: &mut CheckContext) -> Option<TType>
{
    let raw = check_expr(expr, ctx, None);
    let ty = widen_literal(&resolve_type(&raw, &ctx.type_env));
    require_usable(&ty, expr, desc, ctx)
}
