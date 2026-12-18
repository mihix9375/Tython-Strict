//! Subscript assignment checking for Tython.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::{canonical_key, combine_facts, NarrowFacts};
use crate::analysis::subscript_check::check_sub_usable;
use crate::syntax::ast::{Expr, ExprKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::is_assignable;
use crate::types::typesys::{FieldSpec, TType, TypedDictShape};

/// Check subscript assignment `container[key] = value`.
pub(crate) fn check_assign_subscript(
    container: &Expr,
    slice: &SubscriptSlice,
    val_expr: &Expr,
    stmt_span: Span,
    ctx: &mut CheckContext,
)
{
    let Some(cont_t) = check_sub_usable(container, "subscript-assign", ctx) else
    {
        check_expr(val_expr, ctx, None);
        return;
    };
    let SubscriptSlice::Index(idx_expr) = slice else
    {
        check_expr(val_expr, ctx, None);
        ctx.span_error(stmt_span, "TY204", "Slice assignment is not supported");
        return;
    };
    let idx_t = check_expr(idx_expr, ctx, None);
    match &cont_t
    {
        TType::List(elem) =>
        {
            if !is_assignable(&idx_t, &TType::int(), &ctx.type_env)
            {
                ctx.expr_error(idx_expr, "TY204", "List index must be int");
            }
            let vt = check_expr(val_expr, ctx, Some(elem));
            if !is_assignable(&vt, elem, &ctx.type_env)
            {
                ctx.expr_error(val_expr, "TY204", format!("List expects '{}'", format_type(elem)));
            }
        }
        TType::Dict(dk, dv) =>
        {
            if !is_assignable(&idx_t, dk, &ctx.type_env)
            {
                ctx.expr_error(idx_expr, "TY204", "Dict key type mismatch");
            }
            let vt = check_expr(val_expr, ctx, Some(dv));
            if !is_assignable(&vt, dv, &ctx.type_env)
            {
                ctx.expr_error(val_expr, "TY204", format!("Dict expects '{}'", format_type(dv)));
            }
            if let (ExprKind::Name(dname), Some(canon)) = (&container.kind, canonical_key(idx_expr))
            {
                let fact = NarrowFacts
                {
                    var_types: HashMap::new(),
                    dict_keys: HashMap::from([(dname.clone(), BTreeSet::from([canon]))]),
                };
                ctx.facts = combine_facts(&ctx.facts, &fact);
            }
        }
        TType::TypedDict(shape) => assign_shape_sub(shape, idx_expr, val_expr, ctx),
        _ =>
        {
            check_expr(val_expr, ctx, None);
            ctx.span_error(stmt_span, "TY204", format!("Type '{}' is immutable", format_type(&cont_t)));
        }
    }
}

fn assign_shape_sub(
    shape: &TypedDictShape,
    idx_expr: &Expr,
    val_expr: &Expr,
    ctx: &mut CheckContext,
)
{
    let ExprKind::Str(key) = &idx_expr.kind else
    {
        ctx.expr_error(idx_expr, "TY207", "TypedDict key must be a string literal");
        check_expr(val_expr, ctx, None);
        return;
    };
    let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let Some(spec) = f_map.get(key.as_str()) else
    {
        ctx.expr_error(idx_expr, "TY207", format!("Unknown key '{key}'"));
        check_expr(val_expr, ctx, None);
        return;
    };
    let vt = check_expr(val_expr, ctx, Some(&spec.ty));
    if !is_assignable(&vt, &spec.ty, &ctx.type_env)
    {
        ctx.expr_error(val_expr, "TY204", format!("Field '{key}' expects '{}'", format_type(&spec.ty)));
    }
}
