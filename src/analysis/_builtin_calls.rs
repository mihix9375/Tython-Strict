//! Special built-in calls (`isinstance`, `len`, `range`, `enumerate`, `zip`, containers).

use crate::analysis::_call_extra::check_type_call;
use crate::analysis::_hof_calls::check_sorted;
use crate::analysis::_num_builtins::{check_len, check_num_builtin};
use crate::analysis::builtins::{is_hashable, resolve_type_expr};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

pub(crate) use crate::analysis::_dict_get::{check_dict_get, iter_elem_type};

/// Handle special built-ins unless locally shadowed in `ctx.scopes`.
pub(crate) fn check_special_builtin(
    name: &str, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> Option<TType>
{
    if ctx.scopes.lookup(ctx.scope, name).is_some() { return None; }
    if let Some(res) = check_num_builtin(name, call, args, keywords, ctx) { return Some(res); }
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
            if resolve_type_expr(&args[1], ctx).is_none() && !is_untyped_import(&args[1], ctx)
            {
                ctx.expr_error(&args[1], "TY204", "Invalid type argument to isinstance()");
            }
            Some(TType::bool())
        }
        "issubclass" =>
        {
            if args.len() != 2 || !keywords.is_empty()
            {
                ctx.expr_error(call, "TY204", "issubclass() requires exactly 2 positional arguments");
                return Some(TType::bool());
            }
            let t0 = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
            let ok0 = (resolve_type_expr(&args[0], ctx).is_some() && !matches!(&args[0].kind, ExprKind::Tuple(_) | ExprKind::Binary { .. }))
                || matches!(t0, TType::Type(_) | TType::Never) || is_untyped_import(&args[0], ctx);
            if !ok0 { ctx.expr_error(&args[0], "TY204", "issubclass() arg 1 must be a class"); }
            let t1 = resolve_type(&check_expr(&args[1], ctx, None), &ctx.type_env);
            let ok1 = resolve_type_expr(&args[1], ctx).is_some() || matches!(t1, TType::Type(_) | TType::Never) || is_untyped_import(&args[1], ctx);
            if !ok1 { ctx.expr_error(&args[1], "TY204", "issubclass() arg 2 must be a class or tuple of classes"); }
            Some(TType::bool())
        }
        "type" => Some(check_type_call(call, args, keywords, ctx)),
        "sorted" => Some(check_sorted(call, args, keywords, ctx)),
        "len" => Some(check_len(call, args, keywords, ctx)),
        "range" =>
        {
            if !keywords.is_empty() || !(1..=3).contains(&args.len()) { ctx.expr_error(call, "TY204", "range() expects 1 to 3 positional arguments"); }
            let int_t = TType::int();
            for a in args
            {
                let at = check_expr(a, ctx, Some(&int_t));
                if !is_assignable(&at, &int_t, &ctx.type_env) { ctx.expr_error(a, "TY204", format!("range() arg must be int, got '{}'", format_type(&at))); }
            }
            Some(TType::Range)
        }
        "enumerate" | "reversed" =>
        {
            let Some(first) = args.first() else
            {
                ctx.expr_error(call, "TY204", format!("{name}() requires an iterable argument"));
                return Some(TType::Iterator(Box::new(TType::Unknown)));
            };
            let first_t = resolve_type(&check_expr(first, ctx, None), &ctx.type_env);
            let elem = if matches!(first_t, TType::Never) { TType::Never }
            else
            {
                if name == "reversed" && matches!(first_t, TType::Set(_) | TType::Iterator(_))
                {
                    ctx.expr_error(first, "TY204", format!("Type '{}' is not reversible", format_type(&first_t)));
                }
                iter_elem_type(&first_t, first, ctx)
            };
            for a in &args[1..] { check_expr(a, ctx, None); }
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            let inner = if name == "enumerate" { TType::Tuple { elems: vec![TType::int(), elem], variadic: false } } else { elem };
            Some(TType::Iterator(Box::new(inner)))
        }
        "zip" =>
        {
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            let elems: Vec<TType> = args.iter().map(|a|
            {
                let at = resolve_type(&check_expr(a, ctx, None), &ctx.type_env);
                if matches!(at, TType::Never) { TType::Never } else { iter_elem_type(&at, a, ctx) }
            }).collect();
            Some(TType::Iterator(Box::new(TType::Tuple { elems, variadic: false })))
        }
        "any" | "all" =>
        {
            if args.len() != 1 || !keywords.is_empty() { ctx.expr_error(call, "TY204", format!("{name}() takes exactly 1 positional argument")); }
            else
            {
                let at = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
                if !matches!(at, TType::Never) { iter_elem_type(&at, &args[0], ctx); }
            }
            Some(TType::bool())
        }
        "list" | "set" | "dict" | "tuple" if args.is_empty() && keywords.is_empty() => Some(check_empty_ctor(name, call, ctx, expected)),
        "list" | "set" | "dict" | "tuple" if args.len() == 1 && keywords.is_empty() => Some(check_iter_ctor(name, &args[0], ctx)),
        _ => None,
    }
}

fn check_empty_ctor(name: &str, call: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let exp = expected.map(|e| resolve_type(e, &ctx.type_env));
    match name
    {
        "list" => { if !matches!(exp, Some(TType::List(_))) { ctx.expr_error(call, "TY201", "Empty list() requires a type annotation"); } TType::List(Box::new(TType::Never)) }
        "set" => { if !matches!(exp, Some(TType::Set(_))) { ctx.expr_error(call, "TY201", "Empty set() requires a type annotation"); } TType::Set(Box::new(TType::Never)) }
        "dict" => { if !matches!(exp, Some(TType::Dict(_, _) | TType::TypedDict(_))) { ctx.expr_error(call, "TY201", "Empty dict() requires a type annotation"); } TType::Dict(Box::new(TType::Never), Box::new(TType::Never)) }
        _ => TType::Tuple { elems: Vec::new(), variadic: false },
    }
}

fn check_iter_ctor(name: &str, arg: &Expr, ctx: &mut CheckContext) -> TType
{
    let raw = resolve_type(&check_expr(arg, ctx, None), &ctx.type_env);
    if matches!(raw, TType::Never)
    {
        return match name
        {
            "list" => TType::List(Box::new(TType::Never)),
            "set" => TType::Set(Box::new(TType::Never)),
            "dict" => TType::Dict(Box::new(TType::Never), Box::new(TType::Never)),
            _ => TType::Tuple { elems: vec![TType::Never], variadic: true },
        };
    }
    if name == "dict"
    {
        return match &raw
        {
            TType::Dict(k, v) => TType::Dict(k.clone(), v.clone()),
            TType::TypedDict(s) =>
            {
                let vals: Vec<TType> = s.fields.iter().map(|f| f.ty.clone()).collect();
                let vu = if vals.is_empty() { TType::Unknown } else { make_union(vals) };
                TType::Dict(Box::new(TType::str()), Box::new(vu))
            }
            _ =>
            {
                let el = iter_elem_type(&raw, arg, ctx);
                if let TType::Tuple { elems, .. } = el
                {
                    if elems.len() == 2
                    {
                        if !is_hashable(&elems[0], &ctx.type_env) { ctx.expr_error(arg, "TY204", format!("Dict key type '{}' is not hashable", format_type(&elems[0]))); }
                        crate::analysis::_implicit_inval::invalidate_nested_dunders(&elems[0], &["__hash__", "__eq__"], ctx);
                        return TType::Dict(Box::new(elems[0].clone()), Box::new(elems[1].clone()));
                    }
                }
                TType::Dict(Box::new(TType::Unknown), Box::new(TType::Unknown))
            }
        };
    }
    let elem = iter_elem_type(&raw, arg, ctx);
    match name
    {
        "list" => TType::List(Box::new(elem)),
        "set" =>
        {
            if !is_hashable(&elem, &ctx.type_env) { ctx.expr_error(arg, "TY204", format!("Set element type '{}' is not hashable", format_type(&elem))); }
            crate::analysis::_implicit_inval::invalidate_nested_dunders(&elem, &["__hash__", "__eq__"], ctx);
            TType::Set(Box::new(elem))
        }
        _ => TType::Tuple { elems: vec![elem], variadic: true },
    }
}

pub(crate) fn is_untyped_import(expr: &Expr, ctx: &CheckContext) -> bool
{
    let ExprKind::Name(id) = &expr.kind else { return false; };
    ctx.scopes.lookup(ctx.scope, id).is_some_and(|s| s.kind == SymbolKind::Import && matches!(s.ty, TType::Unknown))
}
