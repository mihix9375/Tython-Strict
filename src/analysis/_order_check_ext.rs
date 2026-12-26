//! MRO hashability, dataclass order refresh, strict float methods, len check, truthiness, and async iteration (`#232`, `#233`, `#235`, `#236`, `#243`).

use std::collections::BTreeSet;

use crate::analysis::_dc_extra::collect_compared_dc_fields;
use crate::analysis::_dunder_ops::{dunder_arity_ok, lookup_dunder};
use crate::analysis::_mro_bundle::mro_order;
use crate::analysis::_ops_check::{flatten_members, widen_literal};
use crate::analysis::builtins::is_possibly_none;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, Primitive, TType};

/// MRO-aware hashability check (`#243`).
pub(crate) fn is_hashable_inner(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    match resolve_type(ty, env)
    {
        TType::List(_) | TType::Set(_) | TType::Dict(_, _) | TType::TypedDict(_)
        | TType::DictView(_) | TType::Iterator(_) | TType::Iterable(_) => false,
        TType::Tuple { elems, .. } => elems.iter().all(|e| is_hashable_inner(e, env, seen)),
        TType::Union(ms) => ms.iter().all(|m| is_hashable_inner(m, env, seen)),
        TType::TypeVar { bound: Some(b), .. } => is_hashable_inner(&b, env, seen),
        TType::Class(c) =>
        {
            let cr = refresh_cls_for_order(&c, env);
            if !seen.insert(cr.name.clone()) { return true; }
            let ok = is_hashable_class(&cr, env, seen);
            seen.remove(&cr.name);
            ok
        }
        _ => true,
    }
}

fn is_hashable_class(cls: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let order = mro_order(&TType::Class(cls.clone()), env, true);
    for node in order.iter().rev()
    {
        let TType::Class(m) = node else { continue; };
        if m.methods.iter().any(|(mn, _)| mn == "__hash__") { return true; }
        if m.attrs.iter().any(|f| f.name == "__hash__" && matches!(resolve_type(&f.ty, env), TType::Primitive(Primitive::None))) { return false; }
        if m.is_dataclass
        {
            if !m.is_frozen && !m.unsafe_hash && m.dc_eq { return false; }
            if m.is_frozen || m.unsafe_hash
            {
                let mut fts = Vec::new();
                collect_compared_dc_fields(cls, env, &mut BTreeSet::new(), &mut fts);
                return fts.iter().all(|ft| is_hashable_inner(ft, env, seen));
            }
        }
        if m.methods.iter().any(|(mn, _)| mn == "__eq__") { return false; }
    }
    true
}

/// Refresh dataclass metadata flags from `env` while preserving generic `type_args` (`#235`).
pub(crate) fn refresh_cls_for_order(cls: &ClassType, env: &TypeEnv) -> ClassType
{
    let Some(TType::Class(latest)) = env.get(&cls.name) else { return cls.clone(); };
    if cls.type_args.is_empty() && latest.type_params.is_empty() { return latest.clone(); }
    let mut out = cls.clone();
    out.is_dataclass = latest.is_dataclass;
    out.is_frozen = latest.is_frozen;
    out.is_ordered = latest.is_ordered;
    out.unsafe_hash = latest.unsafe_hash;
    out.dc_eq = latest.dc_eq;
    out
}

/// Check `async for` iterable protocol (`__aiter__` / `__anext__`) (`#233`).
pub(crate) fn async_iter_elem_type(ty: &TType, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = widen_literal(&resolve_type(ty, &ctx.type_env));
    if matches!(res, TType::Never) { return TType::Never; }
    if matches!(res, TType::Unknown) { ctx.expr_error(expr, "TY205", "Cannot async-iterate over 'unknown'"); return TType::Unknown; }
    if is_possibly_none(&res) { ctx.expr_error(expr, "TY206", format!("Cannot async-iterate over possibly None '{}'", format_type(&res))); return TType::Unknown; }
    if let TType::Union(ms) = res { return make_union(ms.iter().map(|m| async_iter_elem_type(m, expr, ctx)).collect()); }
    if matches!(res, TType::Class(_) | TType::Interface(_))
    {
        crate::analysis::_implicit_inval::invalidate_iter_access(&res, expr, true, ctx);
        let Some(ai) = lookup_dunder(&res, "__aiter__", &ctx.type_env) else
        {
            ctx.expr_error(expr, "TY204", format!("Type '{}' is not an async iterable (missing __aiter__)", format_type(&res)));
            return TType::Unknown;
        };
        let ret = resolve_type(&ai.ret, &ctx.type_env);
        if let TType::Iterator(e) | TType::Iterable(e) = ret { return *e; }
        if matches!(ret, TType::Class(_) | TType::Interface(_))
        {
            if let Some(an) = lookup_dunder(&ret, "__anext__", &ctx.type_env)
            {
                let nr = resolve_type(&an.ret, &ctx.type_env);
                return match nr { TType::Awaitable(e) => *e, other => other };
            }
        }
        ctx.expr_error(expr, "TY204", format!("Type '{}' __aiter__ must return an async iterator with __anext__", format_type(&res)));
        return TType::Unknown;
    }
    ctx.expr_error(expr, "TY204", format!("Type '{}' is not an async iterable", format_type(&res)));
    TType::Unknown
}

/// Validate `__bool__` or fallback `__len__` when a value is evaluated in boolean context (`#236`).
pub(crate) fn check_truthy(ty: &TType, expr: &Expr, ctx: &mut CheckContext)
{
    let res = widen_literal(&resolve_type(ty, &ctx.type_env));
    for m in flatten_members(&res)
    {
        if !matches!(m, TType::Class(_) | TType::Interface(_)) { continue; }
        if let Some(bm) = lookup_dunder(&m, "__bool__", &ctx.type_env)
        {
            crate::analysis::_order_check::check_member_order(&m, "__bool__", expr.span, ctx);
            crate::analysis::_call_inval_ext::invalidate_property_access(&m, "__bool__", ctx);
            if !dunder_arity_ok(&bm, 0) { ctx.expr_error(expr, "TY204", format!("'{}' __bool__ must not require arguments", format_type(&m))); }
            if !is_assignable(&bm.ret, &TType::bool(), &ctx.type_env) { ctx.expr_error(expr, "TY204", format!("'{}' __bool__ must return bool, got '{}'", format_type(&m), format_type(&bm.ret))); }
        }
        else if lookup_dunder(&m, "__len__", &ctx.type_env).is_some()
        {
            crate::analysis::_dunder_ops::check_user_len(&m, expr, ctx);
        }
    }
}

pub(crate) fn is_unbound_float_method(expr: &Expr, ctx: &CheckContext) -> bool
{
    matches!(&expr.kind, ExprKind::Attribute { value, .. }
        if matches!(&value.kind, ExprKind::Name(n) if n == "float") && ctx.scopes.lookup(ctx.scope, "float").is_none())
}

pub(crate) fn is_unshadowed_name(expr: &Expr, target: &str, ctx: &CheckContext) -> bool
{
    matches!(&expr.kind, ExprKind::Name(n) if n == target && ctx.scopes.lookup(ctx.scope, target).is_none())
}

pub(crate) fn check_strict_float_arg(arg_t: &TType, err_node: &Expr, desc: &str, ctx: &mut CheckContext)
{
    let res = widen_literal(&resolve_type(arg_t, &ctx.type_env));
    if flatten_members(&res).iter().any(|m| !matches!(widen_literal(m), TType::Primitive(Primitive::Float) | TType::Never))
    {
        ctx.expr_error(err_node, "TY204", format!("{desc} requires 'float' (not 'int'), got '{}'", format_type(&res)));
    }
}

pub(crate) fn check_hof_callable(callable: &Expr, elem: &TType, err_node: &Expr, desc: &str, ctx: &mut CheckContext)
{
    if is_unbound_float_method(callable, ctx) { check_strict_float_arg(elem, err_node, &format!("{desc}(float.<method>)"), ctx); }
    if is_unshadowed_name(callable, "len", ctx) && !matches!(elem, TType::Never | TType::Unknown) && !type_has_len(elem, &ctx.type_env)
    {
        ctx.expr_error(err_node, "TY204", format!("{desc}() callable 'len' cannot be applied to '{}'", format_type(elem)));
    }
}

pub(crate) fn check_direct_call_extras(func: &Expr, args: &[Expr], call: &Expr, ctx: &mut CheckContext)
{
    if is_unbound_float_method(func, ctx) { if let Some(a0) = args.first() { if let Some(t0) = ctx.expr_types.get(&a0.id).cloned() { check_strict_float_arg(&t0, a0, "float.<method>()", ctx); } } }
    let ExprKind::Name(bn) = &func.kind else { return; };
    if ctx.scopes.lookup(ctx.scope, bn).is_some() { return; }
    let Some(a0) = args.first() else { return; };
    let Some(t0) = ctx.expr_types.get(&a0.id).cloned() else { return; };
    if bn == "bool" { check_truthy(&t0, a0, ctx); }
    if !ctx.in_func && ctx.checking_top_level
    {
        let dunders: &[&str] = match bn.as_str() { "str" => &["__str__", "__repr__"], "repr" => &["__repr__"], "bool" => &["__bool__", "__len__"], "hash" => &["__hash__"], "int" => &["__int__"], "float" => &["__float__"], "iter" => &["__iter__"], _ => &[] };
        for d in dunders { crate::analysis::_order_check::check_member_order(&t0, d, call.span, ctx); }
    }
}

pub(crate) fn type_has_len(ty: &TType, env: &TypeEnv) -> bool
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never | TType::List(_) | TType::Set(_) | TType::Sequence(_) | TType::Dict(_, _) | TType::Mapping(_)
        | TType::Tuple { .. } | TType::TypedDict(_) | TType::Range | TType::DictView(_)
        | TType::Primitive(Primitive::Str | Primitive::Bytes) => true,
        TType::Union(ms) => !ms.is_empty() && ms.iter().all(|m| type_has_len(m, env)),
        c @ (TType::Class(_) | TType::Interface(_)) =>
            lookup_dunder(&c, "__len__", env).is_some_and(|m| dunder_arity_ok(&m, 0) && is_assignable(&m.ret, &TType::int(), env)),
        _ => false,
    }
}