//! Unified usability guards rejecting `Never`, `unknown` (incl. unions), and `None`.

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::query::{contains_unknown, is_possibly_none, widen_literal};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Validate that `ty` is usable (not `Never`, contains no `unknown`, and is not possibly `None`).
pub(crate) fn require_usable(ty: &TType, expr: &Expr, desc: &str, ctx: &mut CheckContext) -> Option<TType>
{
    let res = resolve_type(ty, &ctx.type_env);
    if matches!(res, TType::Never) { return None; }
    if contains_unknown(&res, &ctx.type_env)
    {
        ctx.expr_error(expr, "TY205", format!("Cannot {desc} 'unknown' without narrowing"));
        return None;
    }
    if is_possibly_none(&res)
    {
        ctx.expr_error(expr, "TY206", format!("Cannot {desc} possibly None '{}'", format_type(&res)));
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
