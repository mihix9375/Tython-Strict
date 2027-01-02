//! `@overload` call resolution, `ParamSpec` substitution, and PEP 695 bound/constraint checks (`#284`, `#285`).

use std::collections::HashMap;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_args::check_func_args_single;
use crate::analysis::expr::check::check_expr;
use crate::syntax::ast::Expr;
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subst::substitute_type_vars;
use crate::types::subtyping::{is_assignable, TypeEnv};
use crate::types::typesys::{FuncType, ParamType, TType};

/// Try each `@overload` signature in declaration order via speculative `CheckContext::probe`.
pub(crate) fn check_overloaded_call(
    fn_t: &FuncType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    for ov in &fn_t.overloads
    {
        if let Some(ret) = ctx.probe(|_, _| true, |c| check_func_args_single(ov, call, args, keywords, c)) { return ret; }
    }
    if let Some(ret) = crate::analysis::decls::overload_check::check_overload_union_call(&fn_t.overloads, call, args, keywords, ctx) { return ret; }
    for a in args { check_expr(a, ctx, None); }
    for (_, kv) in keywords { check_expr(kv, ctx, None); }
    ctx.expr_error(call, "TY204", format!("No overload matches call arguments ({} overload(s) tried)", fn_t.overloads.len()));
    TType::Never
}

/// Enforce PEP 695/696 `tp_bounds` on inferred type-variable mappings (widening constrained `TypeVar`s).
pub(crate) fn check_tp_bounds(
    tp_bounds: &[(String, Vec<TType>, bool)], map: &mut HashMap<String, TType>,
    span: Span, ctx: &mut CheckContext,
)
{
    for (tv, bounds, is_constrained) in tp_bounds
    {
        let Some(inferred) = map.get(tv).cloned() else { continue; };
        if matches!(inferred, TType::Never | TType::Error | TType::Unknown) { continue; }
        if *is_constrained
        {
            if let Some(matched) = bounds.iter().find(|c| is_assignable(&inferred, c, &ctx.type_env))
            {
                map.insert(tv.clone(), matched.clone());
            }
            else
            {
                let opts = bounds.iter().map(format_type).collect::<Vec<_>>().join(", ");
                ctx.span_error(span, "TY204", format!("Type '{}' for '{tv}' does not match constraints ({opts})", format_type(&inferred)));
            }
        }
        else if let Some(ub) = bounds.first()
        {
            if !is_assignable(&inferred, ub, &ctx.type_env)
            {
                ctx.span_error(span, "TY204", format!("Type '{}' for '{tv}' is not assignable to bound '{}'", format_type(&inferred), format_type(ub)));
            }
        }
    }
}

/// Check `tp_bounds` during explicit class/interface generic subscripting (`Box[str]`).
pub(crate) fn check_explicit_tp_bounds(
    type_params: &[String], tp_bounds: &[(String, Vec<TType>, bool)], args: &[TType],
    env: &TypeEnv, filename: &str, span: Span, diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
)
{
    for (tv, bounds, is_constrained) in tp_bounds
    {
        let Some(idx) = type_params.iter().position(|t| t == tv) else { continue; };
        let Some(arg) = args.get(idx) else { continue; };
        if matches!(arg, TType::Never | TType::Error | TType::Unknown | TType::TypeVar { .. }) { continue; }
        if *is_constrained
        {
            if !bounds.iter().any(|c| is_assignable(arg, c, env))
            {
                let opts = bounds.iter().map(format_type).collect::<Vec<_>>().join(", ");
                diagnostics.push(crate::diagnostics::Diagnostic::error_span(filename, span, "TY204", format!("Type '{}' for '{tv}' does not match constraints ({opts})", format_type(arg))));
            }
        }
        else if let Some(ub) = bounds.first()
        {
            if !is_assignable(arg, ub, env)
            {
                diagnostics.push(crate::diagnostics::Diagnostic::error_span(filename, span, "TY204", format!("Type '{}' for '{tv}' is not assignable to bound '{}'", format_type(arg), format_type(ub))));
            }
        }
    }
}

/// Splice captured `ParamSpec` parameters into a `FuncType` return/parameter signature (`#285`).
pub(crate) fn substitute_param_spec(ty: &TType, ps_map: &HashMap<String, Vec<ParamType>>) -> TType
{
    if ps_map.is_empty() { return ty.clone(); }
    match ty
    {
        TType::Func(f) =>
        {
            let mut params: Vec<ParamType> = f.params.iter().map(|p| ParamType::with_kind(p.name.clone(), substitute_param_spec(&p.ty, ps_map), p.has_default, p.kind)).collect();
            let mut param_spec = f.param_spec.clone();
            if let Some(ref ps) = f.param_spec
            {
                if let Some(captured) = ps_map.get(ps)
                {
                    params.extend(captured.iter().cloned());
                    param_spec = None;
                }
            }
            TType::Func(FuncType
            {
                params, ret: Box::new(substitute_param_spec(&f.ret, ps_map)),
                type_params: f.type_params.clone(), is_async: f.is_async, any_params: f.any_params,
                is_lru_wrapped: f.is_lru_wrapped, orderable_tps: f.orderable_tps.clone(),
                overloads: f.overloads.iter().map(|o| if let TType::Func(fo) = substitute_param_spec(&TType::Func(o.clone()), ps_map) { fo } else { o.clone() }).collect(),
                param_spec, tp_bounds: f.tp_bounds.clone(),
            })
        }
        TType::Union(ms) => crate::types::typesys::make_union(ms.iter().map(|m| substitute_param_spec(m, ps_map)).collect()),
        TType::List(e) => TType::List(Box::new(substitute_param_spec(e, ps_map))),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| substitute_param_spec(e, ps_map)).collect(), variadic: *variadic },
        _ => ty.clone(),
    }
}

/// Capture a `ParamSpec` binding when unifying `pat` (`Callable[Concatenate[..., P], R]`) against `arg`.
pub(crate) fn capture_param_spec(pat: &FuncType, arg: &FuncType, ps_map: &mut HashMap<String, Vec<ParamType>>)
{
    let Some(ref ps) = pat.param_spec else { return; };
    let lead = pat.params.len();
    if arg.params.len() >= lead
    {
        ps_map.entry(ps.clone()).or_insert_with(|| arg.params[lead..].to_vec());
    }
}

/// Return `true` if `fn_t` accepts a `ParamSpec` and `args`/`keywords` forward matching `*args: P.args` and `**kwargs: P.kwargs`.
pub(crate) fn is_ps_forward(fn_t: &FuncType, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &CheckContext) -> bool
{
    let Some(ref ps) = fn_t.param_spec else { return false; };
    let exp_a = format!("{ps}.args");
    let exp_k = format!("{ps}.kwargs");
    let has_a = args.iter().any(|a| match &a.kind
    {
        crate::syntax::ast::ExprKind::Starred(i) => matches!(&i.kind, crate::syntax::ast::ExprKind::Name(n) if matches!(ctx.lookup_var(n), Some(TType::TypeVar { name, .. }) if name == exp_a)),
        _ => false,
    });
    let has_k = keywords.iter().any(|(k, v)| k.is_none() && matches!(&v.kind, crate::syntax::ast::ExprKind::Name(n) if matches!(ctx.lookup_var(n), Some(TType::TypeVar { name, .. }) if name == exp_k)));
    has_a && has_k
}

/// Check a `ParamSpec`-forwarded call `fn(lead..., *args, **kwargs)`.
pub(crate) fn check_ps_forward(fn_t: &FuncType, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let lead = fn_t.params.len();
    for (i, a) in args.iter().enumerate()
    {
        if let crate::syntax::ast::ExprKind::Starred(inner) = &a.kind { check_expr(inner, ctx, None); }
        else { check_expr(a, ctx, if i < lead { Some(&fn_t.params[i].ty) } else { None }); }
    }
    for (_, kv) in keywords { check_expr(kv, ctx, None); }
    if fn_t.is_async { TType::Awaitable(fn_t.ret.clone()) } else { (*fn_t.ret).clone() }
}

/// Collect `ParamSpec` captures from deferred `(arg_t, param_t)` pairs for direct `logged(add)` calls.
pub(crate) fn collect_ps_map(deferred: &[(&Expr, TType, TType, bool)], env: &TypeEnv) -> HashMap<String, Vec<ParamType>>
{
    let mut ps_map = HashMap::new();
    for (_, arg_t, param_t, _) in deferred
    {
        if let (TType::Func(pf), TType::Func(af)) = (crate::types::subtyping::resolve_type(param_t, env), crate::types::subtyping::resolve_type(arg_t, env))
        {
            capture_param_spec(&pf, &af, &mut ps_map);
        }
    }
    ps_map
}

/// Helper to substitute both `type_vars` and `param_specs` on a decorator or call result.
pub(crate) fn subst_tv_and_ps(ty: &TType, tv_map: &HashMap<String, TType>, ps_map: &HashMap<String, Vec<ParamType>>) -> TType
{
    let t1 = if tv_map.is_empty() { ty.clone() } else { substitute_type_vars(ty, tv_map) };
    substitute_param_spec(&t1, ps_map)
}
