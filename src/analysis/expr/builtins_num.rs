//! Numeric, functional, and I/O built-in call checking (`#20`, `#59`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::attr::check_super_call;
use crate::analysis::expr::builtins_helpers::{check_abs_dunder, check_open_mode, check_sum_dunder};
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dict_get::iter_elem_type;
use crate::analysis::expr::dunders::{check_user_len, invoke_dunder};
use crate::analysis::expr::expected::check_with_default;
use crate::analysis::expr::guard::{check_expr_usable, require_usable};
use crate::analysis::expr::hof::{check_filter_call, check_map_call, check_minmax};
use crate::analysis::expr::ops::widen_literal;
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, LiteralVal, Primitive, TType};

/// Dispatch numeric, functional, I/O, and `super()` special builtins.
pub(crate) fn check_num_builtin(
    name: &str, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> Option<TType>
{
    match name
    {
        "super" => Some(check_super_call(call, args, keywords, ctx)),
        "abs" => Some(check_abs(call, args, keywords, ctx)),
        "round" => Some(check_round(call, args, keywords, ctx)),
        "max" | "min" => Some(check_minmax(name, call, args, keywords, ctx, expected)),
        "sum" => Some(check_sum(call, args, keywords, ctx)),
        "pow" | "divmod" => Some(check_pow_divmod(name, call, args, keywords, ctx)),
        "map" => Some(check_map_call(call, args, keywords, ctx)),
        "filter" => Some(check_filter_call(call, args, keywords, ctx)),
        "iter" => Some(check_iter(call, args, keywords, ctx)),
        "next" => Some(check_next(call, args, keywords, ctx, expected, false)),
        "anext" => Some(check_next(call, args, keywords, ctx, expected, true)),
        "open" => Some(check_open(call, args, keywords, ctx)),
        "callable" =>
        {
            if args.len() != 1 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "callable() takes 1 positional argument"); }
            for a in args { check_expr(a, ctx, None); }
            Some(TType::bool())
        }
        _ => None,
    }
}

fn numeric_dist(ty: &TType) -> Option<TType>
{
    match ty
    {
        TType::Never => Some(TType::Never),
        TType::Primitive(Primitive::Int) | TType::Literal(LiteralVal::Int(_)) => Some(TType::int()),
        TType::Primitive(Primitive::Float) => Some(TType::float()),
        TType::Primitive(Primitive::Complex) => Some(TType::complex()),
        TType::Union(ms) => { let mut out = Vec::with_capacity(ms.len()); for m in ms { out.push(numeric_dist(m)?); } Some(make_union(out)) }
        _ => None,
    }
}

fn safe_iter_elem(arg: &Expr, ctx: &mut CheckContext) -> TType
{
    let t = resolve_type(&check_expr(arg, ctx, None), &ctx.type_env);
    if matches!(t, TType::Never) { TType::Never } else { iter_elem_type(&t, arg, ctx) }
}

fn check_abs(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 1 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "abs() takes exactly 1 positional argument"); return TType::Never; }
    let Some(t) = check_expr_usable(&args[0], "pass to abs()", ctx) else { return TType::Never; };
    if let Some(nt) = numeric_dist(&t) { return if nt == TType::complex() { TType::float() } else { nt }; }
    if let Some(dt) = check_abs_dunder(&t, &args[0], ctx) { return dt; }
    ctx.expr_error(&args[0], "TY204", format!("abs() requires int or float, got '{}'", format_type(&t)));
    TType::Never
}

fn check_round(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let ndigits = if args.len() == 2 && keywords.is_empty() { Some(&args[1]) }
    else if args.len() == 1 && keywords.len() <= 1
    {
        keywords.first().and_then(|(k, v)| if k.as_deref() == Some("ndigits") { Some(v) } else { ctx.expr_error(v, "TY204", "Unexpected keyword in round()"); None })
    }
    else { ctx.expr_error(call, "TY204", "round() expects 1 or 2 arguments"); return TType::Never; };
    let Some(xt) = check_expr_usable(&args[0], "pass to round()", ctx) else { return TType::Never; };
    let Some(num_t) = numeric_dist(&xt).filter(|t| *t != TType::complex()) else { ctx.expr_error(&args[0], "TY204", format!("round() requires int or float, got '{}'", format_type(&xt))); return TType::Never; };
    let Some(nd) = ndigits else { return TType::int(); };
    let nd_t = resolve_type(&check_expr(nd, ctx, None), &ctx.type_env);
    if matches!(nd_t, TType::Primitive(Primitive::None)) { return TType::int(); }
    if !is_assignable(&nd_t, &TType::int(), &ctx.type_env) { ctx.expr_error(nd, "TY204", "round() ndigits must be int or None"); }
    num_t
}

fn check_sum(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if !(1..=2).contains(&args.len()) { ctx.expr_error(call, "TY204", "sum() expects 1 or 2 arguments"); return TType::int(); }
    let elem = safe_iter_elem(&args[0], ctx);
    let elem_r = resolve_type(&elem, &ctx.type_env);
    let mut start_t = None;
    let mut has_flt = matches!(elem_r, TType::Primitive(Primitive::Float));
    for extra in args.get(1..).into_iter().flatten().chain(keywords.iter().map(|(_, v)| v))
    {
        let et = resolve_type(&check_expr(extra, ctx, None), &ctx.type_env);
        if matches!(et, TType::Primitive(Primitive::Float)) { has_flt = true; }
        start_t = Some(et);
    }
    if !matches!(elem_r, TType::Never | TType::Unknown) && numeric_dist(&elem_r).is_none()
    {
        if let Some(dt) = check_sum_dunder(&elem_r, start_t.as_ref(), &args[0], ctx) { return dt; }
        ctx.expr_error(&args[0], "TY204", format!("sum() requires numeric iterable, got '{}'", format_type(&elem)));
    }
    if has_flt { TType::float() } else { TType::int() }
}

fn check_pow_divmod(name: &str, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let ok_len = if name == "pow" { (2..=3).contains(&args.len()) } else { args.len() == 2 };
    if !ok_len || !keywords.is_empty() { ctx.expr_error(call, "TY204", format!("{name}() invalid argument count")); return TType::Never; }
    let mut all_int = true;
    for a in args
    {
        let Some(t) = check_expr_usable(a, &format!("pass to {name}()"), ctx) else { return TType::Never; };
        let Some(nt) = numeric_dist(&t) else { ctx.expr_error(a, "TY204", format!("{name}() requires numeric args, got '{}'", format_type(&t))); return TType::Never; };
        if nt != TType::int() { all_int = false; }
    }
    if name == "pow"
    {
        if args.len() == 3 && !all_int { ctx.expr_error(call, "TY204", "3-argument pow() requires int arguments"); }
        if all_int { TType::int() } else { TType::float() }
    }
    else { let el = if all_int { TType::int() } else { TType::float() }; TType::Tuple { elems: vec![el.clone(), el], variadic: false } }
}

fn check_iter(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if !(1..=2).contains(&args.len()) || !keywords.is_empty() { ctx.expr_error(call, "TY204", "iter() expects 1 or 2 arguments"); return TType::Iterator(Box::new(TType::Unknown)); }
    if args.len() == 1 { return TType::Iterator(Box::new(safe_iter_elem(&args[0], ctx))); }
    let ft = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
    check_expr(&args[1], ctx, None);
    TType::Iterator(Box::new(match ft { TType::Func(f) => *f.ret, _ => TType::Unknown }))
}

fn check_next(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext, expected: Option<&TType>, is_async: bool) -> TType
{
    let fname = if is_async { "anext" } else { "next" };
    let wrap = |t: TType| if is_async { TType::Awaitable(Box::new(t)) } else { t };
    if !(1..=2).contains(&args.len()) || !keywords.is_empty() { ctx.expr_error(call, "TY204", format!("{fname}() expects 1 or 2 positional arguments")); return wrap(TType::Never); }
    let Some(it_t) = check_expr_usable(&args[0], &format!("pass to {fname}()"), ctx) else { return wrap(TType::Never); };
    let elem = match (is_async, it_t)
    {
        (false, TType::Iterator(e)) | (true, TType::AsyncIterator(e)) => *e,
        (false, TType::Generator(g)) => g.0,
        (true, TType::AsyncGenerator(g)) => g.0,
        (false, other @ (TType::Class(_) | TType::Interface(_))) => invoke_dunder(&other, "__next__", &[], &args[0], ctx)
            .unwrap_or_else(|| { ctx.expr_error(&args[0], "TY204", format!("next() requires Iterator, got '{}'", format_type(&other))); TType::Never }),
        (true, other @ (TType::Class(_) | TType::Interface(_))) => invoke_dunder(&other, "__anext__", &[], &args[0], ctx)
            .map(|rt| match resolve_type(&rt, &ctx.type_env) { TType::Awaitable(i) => *i, o => o })
            .unwrap_or_else(|| { ctx.expr_error(&args[0], "TY204", format!("anext() requires AsyncIterator, got '{}'", format_type(&other))); TType::Never }),
        (_, other) => { let exp = if is_async { "AsyncIterator" } else { "Iterator" }; ctx.expr_error(&args[0], "TY204", format!("{fname}() requires {exp}, got '{}'", format_type(&other))); TType::Never }
    };
    wrap(if args.len() == 2 { check_with_default(&args[1], &elem, expected, ctx) } else { elem })
}

fn check_open(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.is_empty() && keywords.is_empty() { ctx.expr_error(call, "TY204", "open() missing required argument 'file'"); }
    if let Some(a0) = args.first()
    {
        let ft = resolve_type(&check_expr(a0, ctx, None), &ctx.type_env);
        let ok = matches!(&ft, TType::Never | TType::Primitive(Primitive::Str | Primitive::Bytes)) || matches!(&ft, TType::Class(c) if matches!(c.name.as_str(), "Path" | "PurePath"));
        if !ok { ctx.expr_error(a0, "TY204", format!("open() file must be str or Path, got '{}'", format_type(&ft))); }
    }
    check_open_mode(args, keywords, ctx)
}

fn has_len(ty: &TType, arg_expr: &Expr, ctx: &mut CheckContext) -> bool
{
    match ty
    {
        TType::TypeVar { bound: Some(b), .. } => has_len(b, arg_expr, ctx),
        TType::List(_) | TType::Set(_) | TType::Sequence(_) | TType::Dict(_, _) | TType::Mapping(_)
        | TType::Tuple { .. } | TType::TypedDict(_) | TType::Range | TType::DictView(_)
        | TType::Primitive(Primitive::Str | Primitive::Bytes) => true,
        TType::Type(inner) if matches!(resolve_type(inner, &ctx.type_env), TType::Class(c) if c.enum_members.is_some()) => true,
        TType::Class(c) if c.is_enum_flag => true,
        TType::Class(_) | TType::Interface(_) => check_user_len(ty, arg_expr, ctx),
        TType::Union(ms) => !ms.is_empty() && ms.iter().all(|m| has_len(m, arg_expr, ctx)),
        _ => false,
    }
}

pub(crate) fn check_len(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    if args.len() != 1 || !keywords.is_empty() { ctx.expr_error(call, "TY204", "len() takes exactly 1 positional argument"); return TType::int(); }
    let widened = widen_literal(&resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env));
    if let Some(arg_t) = require_usable(&widened, &args[0], "call len() on", ctx) { if !has_len(&arg_t, &args[0], ctx) { ctx.expr_error(&args[0], "TY204", format!("Type '{}' has no len()", format_type(&arg_t))); } }
    TType::int()
}
