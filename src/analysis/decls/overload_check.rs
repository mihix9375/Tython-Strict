//! `@overload` implementation compatibility check (`#291`), union overload dispatch, and direct-class check (`#302`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_args::check_func_args_single;
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::struct_sub::func_assignable;
use crate::types::subtyping::{is_assignable, resolve_type, VisitedSet};
use crate::types::typesys::{make_union, FuncType, TType};

/// Verify an `@overload` implementation accepts every overload's parameters and returns a compatible type (`#291`).
pub(crate) fn check_overload_impl_compat(overloads: &[FuncType], impl_fn: &FuncType, span: Span, ctx: &mut CheckContext)
{
    let mut impl_no_ret = impl_fn.clone();
    impl_no_ret.ret = Box::new(TType::none());
    impl_no_ret.is_async = false;
    impl_no_ret.overloads.clear();
    for (idx, ov) in overloads.iter().enumerate()
    {
        let mut ov_no_ret = ov.clone();
        ov_no_ret.ret = Box::new(TType::none());
        ov_no_ret.is_async = false;
        ov_no_ret.overloads.clear();
        let mut vis = VisitedSet::new();
        if !func_assignable(&impl_no_ret, &ov_no_ret, &ctx.type_env, &mut vis)
        {
            ctx.span_error(span, "TY204", format!("Overload #{} signature parameters are incompatible with implementation", idx + 1));
        }
        let r_ok = is_assignable(&ov.ret, &impl_fn.ret, &ctx.type_env)
            || is_assignable(&impl_fn.ret, &ov.ret, &ctx.type_env);
        if !r_ok
        {
            ctx.span_error(span, "TY204", format!("Overload #{} return type '{}' is incompatible with implementation return '{}'", idx + 1, format_type(&ov.ret), format_type(&impl_fn.ret)));
        }
    }
}

/// Return `true` only when `func` directly references a class declaration (`A()` or `mod.A()`),
/// not a variable/parameter typed as `type[A]` or `@classmethod` `cls()` (`#302`).
pub(crate) fn is_direct_class_expr(func: &Expr, ctx: &CheckContext) -> bool
{
    match &func.kind
    {
        ExprKind::Name(n) => ctx.scopes.lookup(ctx.scope, n).is_some_and(|s| s.kind == SymbolKind::Class),
        ExprKind::Attribute { value, attr } =>
        {
            if let Some(vt) = ctx.expr_types.get(&value.id)
            {
                let rv = resolve_type(vt, &ctx.type_env);
                if let TType::Module(m) = rv
                {
                    return m.members.iter().any(|(k, t)| k == attr && matches!(t, TType::Type(_)));
                }
                if let TType::Type(inner) = rv
                {
                    if let TType::Class(c) = resolve_type(&inner, &ctx.type_env)
                    {
                        return c.attrs.iter().any(|a| a.name == *attr && a.is_class_var && matches!(a.ty, TType::Type(_)));
                    }
                }
            }
            false
        }
        ExprKind::Subscript { value, .. } => is_direct_class_expr(value, ctx),
        _ => false,
    }
}

/// Try dispatching an overloaded call across union-expanded positional argument types (`#291`).
pub(crate) fn check_overload_union_call(
    overloads: &[FuncType], call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> Option<TType>
{
    let arg_ts: Vec<TType> = args.iter().map(|a|
    {
        ctx.probe(|_, _| true, |c| crate::analysis::expr::check::check_expr(a, c, None)).unwrap_or(TType::Unknown)
    }).collect();
    if !arg_ts.iter().any(|t| matches!(resolve_type(t, &ctx.type_env), TType::Union(_))) { return None; }
    let mut combos: Vec<Vec<TType>> = vec![Vec::new()];
    for t in &arg_ts
    {
        let r = resolve_type(t, &ctx.type_env);
        let parts = match r { TType::Union(ms) => ms, o => vec![o] };
        let mut next = Vec::new();
        for pfx in &combos
        {
            for part in &parts
            {
                if next.len() >= 16 { return None; }
                let mut row = pfx.clone();
                row.push(part.clone());
                next.push(row);
            }
        }
        combos = next;
    }
    let mut rets = Vec::new();
    for combo in combos
    {
        let mut matched = None;
        for ov in overloads
        {
            if ov.params.len() >= combo.len() && keywords.is_empty()
                && combo.iter().zip(ov.params.iter()).all(|(at, p)| is_assignable(at, &p.ty, &ctx.type_env))
                && ov.params[combo.len()..].iter().all(|p| p.has_default)
            {
                matched = Some((*ov.ret).clone());
                break;
            }
            if keywords.is_empty() && combo.len() == args.len()
            {
                if let Some(rt) = ctx.probe(|_, _| true, |c| check_func_args_single(ov, call, args, keywords, c)) { matched = Some(rt); break; }
            }
        }
        rets.push(matched?);
    }
    for a in args { crate::analysis::expr::check::check_expr(a, ctx, None); }
    for (_, kv) in keywords { crate::analysis::expr::check::check_expr(kv, ctx, None); }
    Some(make_union(rets))
}
