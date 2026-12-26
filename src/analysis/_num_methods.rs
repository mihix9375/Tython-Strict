//! Built-in method signatures for `int`, `float`, and `bool` (`#200`).

use crate::types::typesys::{FuncType, ParamType, TType};

fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
fn fn_t(params: Vec<ParamType>, ret: TType) -> TType
{
    TType::Func(FuncType
    {
        params,
        ret: Box::new(ret),
        type_params: Vec::new(),
        is_async: false,
        any_params: false,
        is_lru_wrapped: false,
        orderable_tps: Vec::new(),
    })
}

/// Built-in methods available on `int` and `bool` instances (or unbound on `int`/`bool`).
pub(super) fn int_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "bit_length" | "bit_count" | "conjugate" | "__abs__" | "__neg__" | "__pos__" | "__invert__"
        | "__int__" => Some(fn_t(vec![], TType::int())),
        "__float__" => Some(fn_t(vec![], TType::float())),
        "__str__" | "__repr__" => Some(fn_t(vec![], TType::str())),
        "to_bytes" => Some(fn_t(vec![p("length", TType::int(), true), p("byteorder", TType::str(), true)], TType::bytes())),
        "as_integer_ratio" => Some(fn_t(vec![], TType::Tuple { elems: vec![TType::int(), TType::int()], variadic: false })),
        _ => None,
    }
}

/// Built-in methods available on `float` instances (or unbound on `float`).
pub(super) fn float_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "is_integer" => Some(fn_t(vec![], TType::bool())),
        "hex" | "__str__" | "__repr__" => Some(fn_t(vec![], TType::str())),
        "conjugate" | "__abs__" | "__neg__" | "__pos__" | "__float__" => Some(fn_t(vec![], TType::float())),
        "__int__" => Some(fn_t(vec![], TType::int())),
        "as_integer_ratio" => Some(fn_t(vec![], TType::Tuple { elems: vec![TType::int(), TType::int()], variadic: false })),
        _ => None,
    }
}

/// Check user `__abs__` dunder (`#199`, `#188`).
pub(super) fn check_abs_dunder(ty: &TType, arg_expr: &crate::syntax::ast::Expr, ctx: &mut crate::analysis::check_ctx::CheckContext) -> Option<TType>
{
    let m = crate::analysis::_dunder_ops::lookup_dunder(ty, "__abs__", &ctx.type_env)?;
    crate::analysis::_order_check::check_member_order(ty, "__abs__", arg_expr.span, ctx);
    if !crate::analysis::_dunder_ops::dunder_arity_ok(&m, 0) { ctx.expr_error(arg_expr, "TY204", "Method '__abs__' must not require arguments"); return Some(TType::Never); }
    crate::analysis::_call_inval_ext::invalidate_property_access(ty, "__abs__", ctx);
    let ret = *m.ret;
    Some(match (ty, &ret) { (TType::Class(c), TType::TypeRef(r)) if r == &c.name => ty.clone(), _ => ret })
}

/// Check `sum()` over user types implementing `__add__` (+ `__radd__` when no `start` given) (`#199`).
pub(super) fn check_sum_dunder(elem: &TType, start_t: Option<&TType>, arg_expr: &crate::syntax::ast::Expr, ctx: &mut crate::analysis::check_ctx::CheckContext) -> Option<TType>
{
    use crate::analysis::_dunder_ops::lookup_dunder;
    use crate::types::subtyping::is_assignable;
    if !matches!(elem, TType::Class(_) | TType::Interface(_)) { return None; }
    let add_m = lookup_dunder(elem, "__add__", &ctx.type_env)?;
    let add_ok = add_m.params.first().is_some_and(|p0| is_assignable(elem, &p0.ty, &ctx.type_env));
    if !add_ok { return None; }
    crate::analysis::_order_check::check_member_order(elem, "__add__", arg_expr.span, ctx);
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
    crate::analysis::_implicit_inval::invalidate_dunders_if_defined(elem, &["__add__", "__radd__"], ctx);
    let ret = *add_m.ret;
    Some(match (elem, &ret) { (TType::Class(c), TType::TypeRef(r)) if r == &c.name => elem.clone(), _ => ret })
}

/// Resolve `open()` return type from literal/const/dynamic `mode` (`#207`).
pub(super) fn check_open_mode(args: &[crate::syntax::ast::Expr], keywords: &[(Option<String>, crate::syntax::ast::Expr)], ctx: &mut crate::analysis::check_ctx::CheckContext) -> TType
{
    use crate::analysis::_stdlib_stubs_io::{binary_file_io_class, file_io_class};
    use crate::syntax::ast::ExprKind;
    use crate::types::subtyping::resolve_type;
    use crate::types::typesys::{make_union, LiteralVal};
    let mode_expr = args.get(1).or_else(|| keywords.iter().find(|(k, _)| k.as_deref() == Some("mode")).map(|(_, v)| v));
    for a in args.iter().skip(1) { crate::analysis::expr_check::check_expr(a, ctx, None); }
    for (_, kv) in keywords { crate::analysis::expr_check::check_expr(kv, ctx, None); }
    let Some(me) = mode_expr else { return TType::Class(file_io_class()); };
    let lit_mode: Option<bool> = match &me.kind
    {
        ExprKind::Str(s) => Some(s.contains('b')),
        ExprKind::Name(n) =>
        {
            let is_mod_const = ctx.scopes.lookup(ctx.scope, n).is_some_and(|s| s.kind == crate::analysis::scope::SymbolKind::Const)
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
    f: &FuncType, kw_val: &crate::syntax::ast::Expr, elem: &TType, call_desc: &str,
    ctx: &mut crate::analysis::check_ctx::CheckContext,
) -> TType
{
    use crate::analysis::_call_extra::unify_tv;
    use crate::analysis::type_subst::substitute_type_vars;
    use crate::types::format::format_type;
    use crate::types::subtyping::is_assignable;
    use crate::types::typesys::ParamKind;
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
        crate::analysis::_order_check_ext::check_hof_callable(kw_val, elem, kw_val, call_desc, ctx);
        let (mut map, mut locked) = (std::collections::HashMap::new(), std::collections::HashSet::new());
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
