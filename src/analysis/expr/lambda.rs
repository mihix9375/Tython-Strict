//! Lambda expression checking with default inference, single-eval IIFE, and clear TY205 diagnostics.

use std::collections::HashSet;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::expected::extract_callable_expected;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::syntax::ast::{Expr, ParamKind as AstPK, ParamNode};
use crate::types::format::format_type;
use crate::types::subtyping::is_assignable;
use crate::types::typesys::{FuncType, ParamKind, ParamType, Primitive, TType};

fn map_pk(pk: AstPK) -> ParamKind
{
    match pk
    {
        AstPK::PosOnly => ParamKind::PosOnly,
        AstPK::PosOrKw => ParamKind::PosOrKw,
        AstPK::VarArgs => ParamKind::VarArgs,
        AstPK::KwOnly => ParamKind::KwOnly,
        AstPK::KwArgs => ParamKind::KwArgs,
    }
}

/// Check `lambda params: body` using expected `Callable` param types and default value types.
pub(crate) fn check_lambda(params: &[ParamNode], body: &Expr, expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let exp_fn = extract_callable_expected(expected, &ctx.type_env);
    let mut p_types = Vec::with_capacity(params.len());
    let mut def_types = Vec::with_capacity(params.len());
    let mut unann_names = Vec::new();
    for (idx, p) in params.iter().enumerate()
    {
        let exp_p = exp_fn.as_ref().and_then(|f| f.params.get(idx)).map(|ep| ep.ty.clone());
        let def_t = p.default.as_ref().map(|d|
        {
            let dt = check_expr(d, ctx, exp_p.as_ref());
            if let Some(ep) = &exp_p
            {
                if !is_assignable(&dt, ep, &ctx.type_env)
                {
                    ctx.expr_error(d, "TY204", format!("Default type '{}' incompatible with '{}'", format_type(&dt), format_type(ep)));
                }
            }
            dt
        });
        let pt = match (&exp_p, &def_t)
        {
            (Some(ep), _) if !matches!(ep, TType::Unknown) => ep.clone(),
            (_, Some(dt)) if !matches!(dt, TType::Primitive(Primitive::None)) => dt.clone(),
            _ => { if matches!(p.kind, AstPK::PosOnly | AstPK::PosOrKw | AstPK::KwOnly) { unann_names.push(p.name.clone()); } TType::Unknown }
        };
        def_types.push((pt, p.default.is_some(), map_pk(p.kind)));
    }
    let lam_scope = ctx.child_scope();
    for (p, (pt, has_def, pk)) in params.iter().zip(def_types.into_iter())
    {
        let body_t = match pk
        {
            ParamKind::VarArgs => TType::Tuple { elems: vec![pt.clone()], variadic: true },
            ParamKind::KwArgs => TType::Dict(Box::new(TType::str()), Box::new(pt.clone())),
            _ => pt.clone(),
        };
        if !ctx.scopes.define(lam_scope, Symbol::new(&p.name, body_t, SymbolKind::Param, p.span.line, p.span.col, false))
        {
            ctx.expr_error(expr, "TY101", format!("Duplicate parameter '{}'", p.name));
        }
        p_types.push(ParamType::with_kind(&p.name, pt, has_def, pk));
    }
    let exp_ret = exp_fn.as_ref().map(|f| (*f.ret).clone());
    let prev_diags = ctx.diagnostics.len();
    let saved = ctx.enter_func(lam_scope, exp_ret.clone().unwrap_or(TType::Unknown), ctx.in_class.clone(), ctx.type_env.clone());
    ctx.in_lambda = true;
    let ret_t = check_expr(body, ctx, exp_ret.as_ref());
    ctx.exit_func(saved);
    if !unann_names.is_empty()
    {
        let names = unann_names.join(", ");
        for d in &mut ctx.diagnostics[prev_diags..]
        {
            if d.code == "TY205" && d.message.contains("'unknown'")
            {
                d.message = format!("Unannotated lambda parameter(s) ({names}) have type 'unknown'; add a Callable annotation, default value, or use 'def'");
            }
        }
    }
    TType::Func(FuncType { params: p_types, ret: Box::new(ret_t), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() })
}

/// Immediately-invoked lambda `(lambda a, b: a + b)(1, 2)` evaluates args once and propagates `expected`.
pub(crate) fn check_lambda_iife(
    call: &Expr, lam_expr: &Expr, params: &[ParamNode], body: &Expr,
    args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
    expected: Option<&TType>,
) -> TType
{
    let mut inferred: Vec<ParamType> = params.iter().map(|p| ParamType::with_kind(&p.name, TType::Unknown, p.default.is_some(), map_pk(p.kind))).collect();
    let mut bound: HashSet<usize> = HashSet::new();
    let pos_slots: Vec<usize> = inferred.iter().enumerate().filter(|(_, p)| matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).map(|(i, _)| i).collect();
    let mut pos_cur = 0usize;
    for a in args
    {
        let t = check_expr(a, ctx, None);
        if let Some(&idx) = pos_slots.get(pos_cur)
        {
            pos_cur += 1;
            bound.insert(idx);
            inferred[idx].ty = t;
        }
        else if let Some(vi) = inferred.iter().position(|p| p.kind == ParamKind::VarArgs)
        {
            bound.insert(vi);
        }
        else { ctx.expr_error(a, "TY204", format!("Expected at most {} positional args", pos_slots.len())); }
    }
    for (kn, kv) in keywords
    {
        let t = check_expr(kv, ctx, None);
        if let Some(name) = kn
        {
            if let Some(idx) = inferred.iter().position(|p| p.name == *name && p.kind != ParamKind::PosOnly)
            {
                if !bound.insert(idx) { ctx.expr_error(kv, "TY204", format!("Multiple values for argument '{name}'")); }
                inferred[idx].ty = t;
            }
            else if let Some(ki) = inferred.iter().position(|p| p.kind == ParamKind::KwArgs)
            {
                bound.insert(ki);
            }
            else { ctx.expr_error(kv, "TY204", format!("Unexpected keyword argument '{name}'")); }
        }
    }
    let exp_ret = expected.cloned().unwrap_or(TType::Unknown);
    let exp_fn = TType::Func(FuncType { params: inferred, ret: Box::new(exp_ret), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() });
    let lam_t = check_lambda(params, body, lam_expr, ctx, Some(&exp_fn));
    ctx.expr_types.insert(lam_expr.id, lam_t.clone());
    if let TType::Func(f) = lam_t
    {
        for (idx, p) in f.params.iter().enumerate()
        {
            if bound.contains(&idx) || p.has_default || matches!(p.kind, ParamKind::VarArgs | ParamKind::KwArgs) { continue; }
            ctx.expr_error(call, "TY204", format!("Missing required argument '{}'", p.name));
        }
        return *f.ret;
    }
    TType::Unknown
}
