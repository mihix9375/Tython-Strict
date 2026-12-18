//! Iterable element extraction and `dict.get()` checking for Tython.

use std::collections::HashMap;

use crate::analysis::_ops_check::widen_literal;
use crate::analysis::builtins::is_possibly_none;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FieldSpec, Primitive, TType};

/// Extract element type of an iterable or emit `TY205`/`TY206`/`TY204`.
pub(crate) fn iter_elem_type(ty: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = widen_literal(&resolve_type(ty, &ctx.type_env));
    if matches!(res, TType::Unknown)
    {
        ctx.expr_error(expr, "TY205", "Cannot iterate over 'unknown' without narrowing");
        return TType::Unknown;
    }
    if is_possibly_none(&res)
    {
        ctx.expr_error(expr, "TY206", format!("Cannot iterate over possibly None '{}'", format_type(&res)));
        return TType::Unknown;
    }
    match res
    {
        TType::List(e) | TType::Set(e) => *e,
        TType::Dict(k, _) => *k,
        TType::TypedDict(_) | TType::Primitive(Primitive::Str) => TType::str(),
        TType::Primitive(Primitive::Bytes) => TType::int(),
        TType::Tuple { elems, .. } => if elems.is_empty() { TType::Never } else { make_union(elems) },
        other =>
        {
            ctx.expr_error(expr, "TY204", format!("Type '{}' is not iterable", format_type(&other)));
            TType::Unknown
        }
    }
}

/// Special-case `dict.get()` and `TypedDictShape.get()` for accurate optional return types.
pub(crate) fn check_dict_get(
    call: &Expr,
    recv_expr: &Expr,
    args: &[Expr],
    keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext,
) -> Option<TType>
{
    let raw = check_expr(recv_expr, ctx, None);
    let recv = resolve_type(&raw, &ctx.type_env);
    if matches!(recv, TType::Never) { return Some(TType::Never); }
    if matches!(recv, TType::Unknown)
    {
        ctx.expr_error(recv_expr, "TY205", "Cannot access '.get' on 'unknown'");
        return Some(TType::Never);
    }
    if is_possibly_none(&recv)
    {
        ctx.expr_error(recv_expr, "TY206", "Cannot access '.get' on possibly None value");
        return Some(TType::Never);
    }
    if !matches!(recv, TType::Dict(_, _) | TType::TypedDict(_)) { return None; }
    if !(1..=2).contains(&args.len()) || !keywords.is_empty()
    {
        ctx.expr_error(call, "TY204", "dict.get() expects 1 or 2 positional arguments");
        return Some(TType::Never);
    }
    let key_t = check_expr(&args[0], ctx, None);
    let def_t = if args.len() == 2 { check_expr(&args[1], ctx, None) } else { TType::none() };
    match recv
    {
        TType::Dict(k, v) =>
        {
            if !is_assignable(&key_t, &k, &ctx.type_env)
            {
                ctx.expr_error(&args[0], "TY204", format!("Invalid dict key type '{}'", format_type(&key_t)));
            }
            Some(make_union(vec![*v, def_t]))
        }
        TType::TypedDict(shape) =>
        {
            let ExprKind::Str(key_s) = &args[0].kind else
            {
                ctx.expr_error(&args[0], "TY207", "TypedDict .get() key must be a string literal");
                return Some(TType::Never);
            };
            let f_map: HashMap<&str, &FieldSpec> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
            let Some(spec) = f_map.get(key_s.as_str()) else
            {
                let label = shape.name.as_deref().unwrap_or("dict shape");
                ctx.expr_error(&args[0], "TY207", format!("Unknown key '{key_s}' on {label}"));
                return Some(TType::Never);
            };
            Some(make_union(vec![spec.ty.clone(), def_t]))
        }
        _ => None,
    }
}
