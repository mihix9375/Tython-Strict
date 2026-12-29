//! Helpers for `abs`/`sum` dunders, `open()` mode resolution, and `key=` callables (`#182`, `#186`, `#199`, `#207`).

use std::collections::{HashMap, HashSet};

use crate::analysis::modules::stdlib::builder::{binary_file_io_class, file_io_class};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_extra::unify_tv;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::{invoke_dunder, lookup_dunder};
use crate::analysis::scope::SymbolKind;
use crate::analysis::type_subst::substitute_type_vars;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FuncType, LiteralVal, ParamKind, TType};

/// Check user `__abs__` dunder (`#199`, `#188`).
pub(super) fn check_abs_dunder(ty: &TType, arg_expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    invoke_dunder(ty, "__abs__", &[], arg_expr, ctx)
}

/// Check `sum()` over user types implementing `__add__` (+ `__radd__` when no `start` given) (`#199`).
pub(super) fn check_sum_dunder(elem: &TType, start_t: Option<&TType>, arg_expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    if !matches!(elem, TType::Class(_) | TType::Interface(_)) { return None; }
    let add_m = lookup_dunder(elem, "__add__", &ctx.type_env)?;
    let add_ok = add_m.params.first().is_some_and(|p0| is_assignable(elem, &p0.ty, &ctx.type_env));
    if !add_ok { return None; }
    crate::analysis::dep_order::check_member_order(elem, "__add__", arg_expr.span, ctx);
    if let Some(st) = start_t
    {
        let st_ok = is_assignable(st, elem, &ctx.type_env)
            || lookup_dunder(elem, "__radd__", &ctx.type_env).is_some_and(|rm| rm.params.first().is_some_and(|p0| is_assignable(st, &p0.ty, &ctx.type_env)));
        if !st_ok { return None; }
    }
    else
    {
        let radd_ok = lookup_dunder(elem, "__radd__", &ctx.type_env).is_some_and(|rm| rm.params.first().is_some_and(|p0| is_assignable(&TType::int(), &p0.ty, &ctx.type_env)));
        if !radd_ok { return None; }
    }
    crate::analysis::effects::invalidate_dunders(elem, &["__add__", "__radd__"], ctx);
    let ret = *add_m.ret;
    Some(match (elem, &ret) { (TType::Class(c), TType::TypeRef(r)) if r == &c.name || r == &c.def_id => elem.clone(), _ => ret })
}

/// Resolve `open()` return type from literal/const/dynamic `mode` (`#207`).
pub(super) fn check_open_mode(args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let mode_expr = args.get(1).or_else(|| keywords.iter().find(|(k, _)| k.as_deref() == Some("mode")).map(|(_, v)| v));
    for a in args.iter().skip(1) { check_expr(a, ctx, None); }
    for (_, kv) in keywords { check_expr(kv, ctx, None); }
    let Some(me) = mode_expr else { return TType::Class(file_io_class()); };
    let lit_mode: Option<bool> = match &me.kind
    {
        ExprKind::Str(s) => Some(s.contains('b')),
        ExprKind::Name(n) =>
        {
            let is_mod_const = ctx.scopes.lookup(ctx.scope, n).is_some_and(|s| s.kind == SymbolKind::Const)
                && (!ctx.in_func || ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, n).is_none());
            if is_mod_const { ctx.const_str_values.get(n).map(|s| s.contains('b')) } else { None }
        }
        _ => None,
    };
    if let Some(is_bin) = lit_mode
    {
        return if is_bin { TType::Class(binary_file_io_class()) } else { TType::Class(file_io_class()) };
    }
    let mt = ctx.expr_types.get(&me.id).cloned().map(|t| resolve_type(&t, &ctx.type_env)).unwrap_or(TType::Unknown);
    if let TType::Literal(LiteralVal::Str(s)) = mt
    {
        return if s.contains('b') { TType::Class(binary_file_io_class()) } else { TType::Class(file_io_class()) };
    }
    if let TType::Union(ms) = mt
    {
        if ms.iter().all(|m| matches!(m, TType::Literal(LiteralVal::Str(_))))
        {
            let has_b = ms.iter().any(|m| matches!(m, TType::Literal(LiteralVal::Str(s)) if s.contains('b')));
            let has_t = ms.iter().any(|m| matches!(m, TType::Literal(LiteralVal::Str(s)) if !s.contains('b')));
            return match (has_t, has_b)
            {
                (false, true) => TType::Class(binary_file_io_class()),
                (true, false) => TType::Class(file_io_class()),
                _ => make_union(vec![TType::Class(file_io_class()), TType::Class(binary_file_io_class())]),
            };
        }
    }
    make_union(vec![TType::Class(file_io_class()), TType::Class(binary_file_io_class())])
}

/// Validate `key=` callable arity and element compatibility for `sorted`/`min`/`max`/`list.sort` (`#182`, `#186`).
pub(super) fn check_key_callable(
    f: &FuncType, kw_val: &Expr, elem: &TType, call_desc: &str, ctx: &mut CheckContext,
) -> TType
{
    if f.any_params { return (*f.ret).clone(); }
    let min_req = f.params.iter().filter(|p| !p.has_default && matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).count();
    let max_pos = if f.params.iter().any(|p| p.kind == ParamKind::VarArgs) { usize::MAX } else { f.params.iter().filter(|p| matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).count() };
    let req_kw = f.params.iter().any(|p| !p.has_default && p.kind == ParamKind::KwOnly);
    if min_req > 1 || max_pos < 1 || req_kw
    {
        ctx.expr_error(kw_val, "TY204", format!("{call_desc}() key callable must accept 1 positional argument"));
        return (*f.ret).clone();
    }
    if let Some(p0) = f.params.iter().find(|p| matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw | ParamKind::VarArgs))
    {
        crate::analysis::expr::runtime_checks::check_hof_callable(kw_val, elem, kw_val, call_desc, ctx);
        let (mut map, mut locked) = (HashMap::new(), HashSet::new());
        if !f.type_params.is_empty() { unify_tv(&p0.ty, elem, &mut map, &mut locked, false, &ctx.type_env); }
        let ep = substitute_type_vars(&p0.ty, &map);
        if !matches!(elem, TType::Never | TType::Unknown) && !is_assignable(elem, &ep, &ctx.type_env)
        {
            ctx.expr_error(kw_val, "TY204", format!("{call_desc}() key argument '{}' incompatible with '{}'", format_type(elem), format_type(&ep)));
        }
        return substitute_type_vars(&f.ret, &map);
    }
    (*f.ret).clone()
}

pub(super) fn check_empty_ctor(name: &str, call: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let exp_m = expected.map(|e| crate::types::query::flatten_union(&crate::types::subtyping::narrow_none(&resolve_type(e, &ctx.type_env), false))).unwrap_or_default();
    let has = |pred: fn(&TType) -> bool| exp_m.iter().any(|m| pred(&resolve_type(m, &ctx.type_env)));
    match name
    {
        "list" => { if !has(|t| matches!(t, TType::List(_) | TType::Sequence(_) | TType::Iterable(_))) { ctx.expr_error(call, "TY201", "Empty list() requires a type annotation"); } TType::List(Box::new(TType::Never)) }
        "set" => { if !has(|t| matches!(t, TType::Set(_))) { ctx.expr_error(call, "TY201", "Empty set() requires a type annotation"); } TType::Set(Box::new(TType::Never)) }
        "dict" => { if !has(|t| matches!(t, TType::Dict(_, _) | TType::Mapping(_) | TType::TypedDict(_))) { ctx.expr_error(call, "TY201", "Empty dict() requires a type annotation"); } TType::Dict(Box::new(TType::Never), Box::new(TType::Never)) }
        _ => TType::Tuple { elems: Vec::new(), variadic: false },
    }
}

pub(super) fn check_iter_ctor(name: &str, arg: &Expr, ctx: &mut CheckContext) -> TType
{
    use crate::analysis::builtins::is_hashable;
    use crate::analysis::expr::dict_get::iter_elem_type;
    let raw = resolve_type(&check_expr(arg, ctx, None), &ctx.type_env);
    if matches!(raw, TType::Never)
    {
        return match name { "list" => TType::List(Box::new(TType::Never)), "set" => TType::Set(Box::new(TType::Never)), "dict" => TType::Dict(Box::new(TType::Never), Box::new(TType::Never)), _ => TType::Tuple { elems: vec![TType::Never], variadic: true } };
    }
    if name == "dict"
    {
        return match &raw
        {
            TType::Dict(k, v) => TType::Dict(k.clone(), v.clone()),
            TType::TypedDict(s) => TType::Dict(Box::new(TType::str()), Box::new(if s.fields.is_empty() { TType::Unknown } else { make_union(s.fields.iter().map(|f| f.ty.clone()).collect()) })),
            _ =>
            {
                if let TType::Tuple { elems, .. } = iter_elem_type(&raw, arg, ctx)
                {
                    if elems.len() == 2
                    {
                        if !is_hashable(&elems[0], &ctx.type_env) { ctx.expr_error(arg, "TY204", format!("Dict key type '{}' is not hashable", format_type(&elems[0]))); }
                        crate::analysis::effects::invalidate_nested_dunders(&elems[0], &["__hash__", "__eq__"], ctx);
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
        "set" => { if !is_hashable(&elem, &ctx.type_env) { ctx.expr_error(arg, "TY204", format!("Set element type '{}' is not hashable", format_type(&elem))); } crate::analysis::effects::invalidate_nested_dunders(&elem, &["__hash__", "__eq__"], ctx); TType::Set(Box::new(elem)) }
        _ => TType::Tuple { elems: vec![elem], variadic: true },
    }
}
