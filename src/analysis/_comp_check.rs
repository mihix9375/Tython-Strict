//! Comprehension checking (list, set, generator, dict comprehensions) for Tython.

use std::collections::HashSet;

use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::_flow_merge::narrow_assigned_type;
use crate::analysis::_scope_checks::check_not_const_rebind;
use crate::analysis::builtins::{is_hashable, resolve_type_expr};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::{combine_facts, drop_var_facts, extract_narrowing, NarrowFacts};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::syntax::ast::{Comprehension, Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, FuncType, ParamType, TType};

/// Kind of non-dict comprehension (`list`, `set`, or `generator`).
pub(crate) enum CompKind { List, Set, Gen }

/// Return container variable name if `iter_expr` is a `Dict` / `TypedDict` variable or `.keys()` call.
pub(crate) fn extract_dict_iter_name<'a>(iter_expr: &'a Expr, iter_t: &TType, ctx: &CheckContext) -> Option<&'a str>
{
    let is_dict = |t: &TType| matches!(resolve_type(t, &ctx.type_env), TType::Dict(_, _) | TType::TypedDict(_));
    match &iter_expr.kind
    {
        ExprKind::Name(d) if is_dict(iter_t) => Some(d.as_str()),
        ExprKind::Call { func, args, keywords } if args.is_empty() && keywords.is_empty() =>
        {
            let ExprKind::Attribute { value, attr } = &func.kind else { return None; };
            let ExprKind::Name(d) = &value.kind else { return None; };
            if attr == "keys" && ctx.lookup_var(d).as_ref().is_some_and(is_dict) { Some(d.as_str()) } else { None }
        }
        _ => None,
    }
}

fn bind_comp_gens(gens: &[Comprehension], ctx: &mut CheckContext) -> (ScopeId, NarrowFacts, HashSet<String>)
{
    let (prev_scope, prev_facts, prev_unassigned) = (ctx.scope, ctx.facts.clone(), ctx.unassigned.clone());
    ctx.scope = ctx.child_scope();
    for gen in gens
    {
        let iter_t = check_expr(&gen.iter, ctx, None);
        let elem_t = iter_elem_type(&iter_t, &gen.iter, ctx);
        bind_comp_target(&gen.target, &elem_t, ctx);
        if let (ExprKind::Name(k), Some(dname)) = (&gen.target.kind, extract_dict_iter_name(&gen.iter, &iter_t, ctx))
        {
            ctx.facts.dict_keys.entry(dname.to_string()).or_default().insert(format!("name:{k}"));
        }
        for cond in &gen.ifs
        {
            check_expr(cond, ctx, None);
            let (t_f, _) = extract_narrowing(cond, &|n| ctx.lookup_var(n), &|e| resolve_type_expr(e, ctx), &ctx.type_env);
            ctx.facts = combine_facts(&ctx.facts, &t_f);
        }
    }
    (prev_scope, prev_facts, prev_unassigned)
}

fn bind_comp_target(target: &Expr, elem_t: &TType, ctx: &mut CheckContext)
{
    let (line, col) = (target.span.line, target.span.col);
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            ctx.unassigned.remove(id);
            ctx.scopes.redefine(ctx.scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false));
        }
        ExprKind::Starred(inner) => bind_comp_target(inner, &TType::List(Box::new(elem_t.clone())), ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len() { for (sub, st) in elts.iter().zip(elems.iter()) { bind_comp_target(sub, st, ctx); } return; }
            }
            let u = match &res
            {
                TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e) => (**e).clone(),
                TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()),
                _ => TType::Unknown,
            };
            for sub in elts { bind_comp_target(sub, &u, ctx); }
        }
        _ => {}
    }
}

/// Check list, set, and generator comprehension expressions (`#28`, `#38`, `#51`).
pub(crate) fn check_comp(elt: &Expr, gens: &[Comprehension], kind: CompKind, ctx: &mut CheckContext) -> TType
{
    let (prev_scope, prev_facts, prev_unassigned) = bind_comp_gens(gens, ctx);
    let elt_t = check_expr(elt, ctx, None);
    ctx.scope = prev_scope;
    ctx.facts = prev_facts;
    ctx.unassigned = prev_unassigned;
    match kind
    {
        CompKind::List => TType::List(Box::new(elt_t)),
        CompKind::Set =>
        {
            if !matches!(elt_t, TType::Never) && !is_hashable(&elt_t, &ctx.type_env)
            {
                ctx.expr_error(elt, "TY204", format!("Unhashable set element type '{}'", format_type(&elt_t)));
            }
            TType::Set(Box::new(elt_t))
        }
        CompKind::Gen => TType::Iterator(Box::new(elt_t)),
    }
}

/// Check dictionary comprehension expressions (`#38`, `#51`).
pub(crate) fn check_dict_comp(key: &Expr, val: &Expr, gens: &[Comprehension], ctx: &mut CheckContext) -> TType
{
    let (prev_scope, prev_facts, prev_unassigned) = bind_comp_gens(gens, ctx);
    let kt = check_expr(key, ctx, None);
    let vt = check_expr(val, ctx, None);
    ctx.scope = prev_scope;
    ctx.facts = prev_facts;
    ctx.unassigned = prev_unassigned;
    if !matches!(kt, TType::Never) && !is_hashable(&kt, &ctx.type_env)
    {
        ctx.expr_error(key, "TY204", format!("Unhashable dict key type '{}'", format_type(&kt)));
    }
    TType::Dict(Box::new(kt), Box::new(vt))
}

/// Check walrus assignment expression `target := value` (`#63`).
pub(crate) fn check_named_expr(target: &str, value: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if !check_not_const_rebind(target, expr.span, ctx) { check_expr(value, ctx, None); return TType::Never; }
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, target).cloned()
    {
        let vt = check_expr(value, ctx, Some(&sym.ty));
        if !is_assignable(&vt, &sym.ty, &ctx.type_env) { ctx.expr_error(value, "TY204", format!("Cannot assign '{}' to '{target}' ({})", format_type(&vt), format_type(&sym.ty))); }
        ctx.unassigned.remove(target);
        ctx.facts = drop_var_facts(&ctx.facts, target);
        if let Some(nt) = narrow_assigned_type(&sym.ty, &vt, &ctx.type_env) { ctx.facts.var_types.insert(target.to_string(), nt); }
        return vt;
    }
    let vt = check_expr(value, ctx, None);
    ctx.scopes.define(ctx.scope, Symbol::new(target, vt.clone(), SymbolKind::Let, expr.span.line, expr.span.col, false));
    if !ctx.in_func { ctx.runtime_defined.insert(target.to_string()); }
    vt
}

/// Check `lambda params: body` using expected `Callable` param types when available (`#63`).
pub(crate) fn check_lambda(params: &[String], body: &Expr, expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let exp_fn = expected.and_then(|e| match resolve_type(e, &ctx.type_env)
    {
        TType::Func(f) => Some(f),
        TType::Union(ms) => ms.into_iter().find_map(|m| if let TType::Func(f) = resolve_type(&m, &ctx.type_env) { Some(f) } else { None }),
        _ => None,
    });
    let lam_scope = ctx.child_scope();
    let mut p_types = Vec::with_capacity(params.len());
    for (idx, pname) in params.iter().enumerate()
    {
        let pt = exp_fn.as_ref().and_then(|f| f.params.get(idx)).map(|p| p.ty.clone()).unwrap_or(TType::Unknown);
        if !ctx.scopes.define(lam_scope, Symbol::new(pname, pt.clone(), SymbolKind::Param, expr.span.line, expr.span.col, false))
        {
            ctx.expr_error(expr, "TY101", format!("Duplicate parameter '{pname}'"));
        }
        p_types.push(ParamType::new(pname, pt, false));
    }
    let exp_ret = exp_fn.as_ref().map(|f| (*f.ret).clone());
    let saved = ctx.enter_func(lam_scope, exp_ret.clone().unwrap_or(TType::Unknown), ctx.in_class.clone(), ctx.type_env.clone());
    let ret_t = check_expr(body, ctx, exp_ret.as_ref());
    ctx.exit_func(saved);
    TType::Func(FuncType { params: p_types, ret: Box::new(ret_t), type_params: Vec::new(), is_async: false })
}
