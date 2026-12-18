//! Special built-in calls (`isinstance`, `len`, `range`, `enumerate`, `zip`, etc.).

use crate::analysis::_ops_check::widen_literal;
use crate::analysis::builtins::{is_possibly_none, resolve_type_expr};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{Primitive, TType};

pub(crate) use crate::analysis::_dict_get::{check_dict_get, iter_elem_type};

/// Handle special built-ins: `isinstance`, `len`, `range`, `enumerate`, `zip`, `sorted`, `reversed`, `any`, `all`, and empty containers.
pub(crate) fn check_special_builtin(
    name: &str,
    call: &Expr,
    args: &[Expr],
    keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext,
    expected: Option<&TType>,
) -> Option<TType>
{
    match name
    {
        "isinstance" =>
        {
            if args.len() != 2 || !keywords.is_empty()
            {
                ctx.expr_error(call, "TY204", "isinstance() requires exactly 2 positional arguments");
                return Some(TType::bool());
            }
            check_expr(&args[0], ctx, None);
            if resolve_type_expr(&args[1], ctx).is_none() && !is_imported(&args[1], ctx)
            {
                ctx.expr_error(&args[1], "TY204", "Invalid type argument to isinstance()");
            }
            Some(TType::bool())
        }
        "len" => Some(check_len(call, args, keywords, ctx)),
        "range" =>
        {
            let int_t = TType::int();
            for a in args
            {
                let at = check_expr(a, ctx, Some(&int_t));
                if !is_assignable(&at, &int_t, &ctx.type_env)
                {
                    ctx.expr_error(a, "TY204", format!("range() arg must be int, got '{}'", format_type(&at)));
                }
            }
            if !(1..=3).contains(&args.len()) { ctx.expr_error(call, "TY204", "range() expects 1 to 3 arguments"); }
            Some(TType::List(Box::new(TType::int())))
        }
        "enumerate" | "sorted" | "reversed" =>
        {
            let Some(first) = args.first() else
            {
                ctx.expr_error(call, "TY204", format!("{name}() requires an iterable argument"));
                return Some(TType::List(Box::new(TType::Unknown)));
            };
            let first_t = check_expr(first, ctx, None);
            let elem = iter_elem_type(&first_t, first, ctx);
            for a in &args[1..] { check_expr(a, ctx, None); }
            let inner = if name == "enumerate" { TType::Tuple { elems: vec![TType::int(), elem], variadic: false } } else { elem };
            Some(TType::List(Box::new(inner)))
        }
        "zip" =>
        {
            let elems: Vec<TType> = args.iter().map(|a| { let at = check_expr(a, ctx, None); iter_elem_type(&at, a, ctx) }).collect();
            Some(TType::List(Box::new(TType::Tuple { elems, variadic: false })))
        }
        "any" | "all" =>
        {
            if args.len() != 1 { ctx.expr_error(call, "TY204", format!("{name}() takes exactly 1 argument")); }
            else { let at = check_expr(&args[0], ctx, None); iter_elem_type(&at, &args[0], ctx); }
            Some(TType::bool())
        }
        "list" | "set" | "dict" | "tuple" if args.is_empty() && keywords.is_empty() =>
        {
            Some(check_empty_ctor(name, call, ctx, expected))
        }
        _ => None,
    }
}

fn check_len(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 1 || !keywords.is_empty()
    {
        ctx.expr_error(call, "TY204", "len() takes exactly 1 positional argument");
        return TType::int();
    }
    let raw = check_expr(&args[0], ctx, None);
    let arg_t = widen_literal(&resolve_type(&raw, &ctx.type_env));
    if matches!(arg_t, TType::Unknown)
    {
        ctx.expr_error(&args[0], "TY205", "Cannot call len() on 'unknown' without narrowing");
    }
    else if is_possibly_none(&arg_t)
    {
        ctx.expr_error(&args[0], "TY206", "Cannot call len() on possibly None value");
    }
    else if !matches!(
        arg_t,
        TType::List(_) | TType::Set(_) | TType::Dict(_, _) | TType::Tuple { .. } | TType::TypedDict(_)
            | TType::Primitive(Primitive::Str | Primitive::Bytes)
    )
    {
        ctx.expr_error(&args[0], "TY204", format!("Type '{}' has no len()", format_type(&arg_t)));
    }
    TType::int()
}

fn check_empty_ctor(name: &str, call: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let exp = expected.map(|e| resolve_type(e, &ctx.type_env));
    match name
    {
        "list" =>
        {
            if !matches!(exp, Some(TType::List(_))) { ctx.expr_error(call, "TY201", "Empty list() requires a type annotation"); }
            TType::List(Box::new(TType::Never))
        }
        "set" =>
        {
            if !matches!(exp, Some(TType::Set(_))) { ctx.expr_error(call, "TY201", "Empty set() requires a type annotation"); }
            TType::Set(Box::new(TType::Never))
        }
        "dict" =>
        {
            if !matches!(exp, Some(TType::Dict(_, _) | TType::TypedDict(_)))
            {
                ctx.expr_error(call, "TY201", "Empty dict() requires a type annotation");
            }
            TType::Dict(Box::new(TType::Never), Box::new(TType::Never))
        }
        _ => TType::Tuple { elems: Vec::new(), variadic: false },
    }
}

fn is_imported(expr: &Expr, ctx: &CheckContext) -> bool
{
    let ExprKind::Name(id) = &expr.kind else { return false; };
    ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| s.kind == SymbolKind::Import)
}
