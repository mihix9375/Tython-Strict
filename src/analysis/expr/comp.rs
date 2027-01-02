//! Comprehension checking (list, set, generator, dict comprehensions) with expected propagation.

use std::collections::HashSet;

use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::stmt::assign::assign_target_val;
use crate::analysis::builtins::is_hashable;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::expected::{extract_dict_expected, extract_seq_expected};
use crate::analysis::narrowing::{combine_facts, NarrowFacts};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::syntax::ast::{Comprehension, Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

pub(crate) use crate::analysis::expr::lambda::check_lambda;

/// Kind of non-dict comprehension (`list`, `set`, or `generator`).
#[derive(Clone, Copy)]
pub(crate) enum CompKind { List, Set, Gen }

/// Extract `(dict_name, key_var_name)` for `for k in d`, `for k in d.keys()`, or `for k, v in d.items()` (`#117`).
pub(crate) fn extract_dict_loop_key<'a>(target: &Expr, iter_expr: &'a Expr, iter_t: &TType, ctx: &CheckContext) -> Option<(&'a str, String)>
{
    let is_dict = |t: &TType| matches!(resolve_type(t, &ctx.type_env), TType::Dict(_, _) | TType::TypedDict(_));
    match (&target.kind, &iter_expr.kind)
    {
        (ExprKind::Name(k), ExprKind::Name(d)) if is_dict(iter_t) => Some((d.as_str(), k.clone())),
        (ExprKind::Name(k), ExprKind::Call { func, args, keywords }) if args.is_empty() && keywords.is_empty() =>
        {
            let ExprKind::Attribute { value, attr } = &func.kind else { return None; };
            let ExprKind::Name(d) = &value.kind else { return None; };
            if attr == "keys" && ctx.lookup_var(d).as_ref().is_some_and(is_dict) { Some((d.as_str(), k.clone())) } else { None }
        }
        (ExprKind::Tuple(elts), ExprKind::Call { func, args, keywords }) if elts.len() == 2 && args.is_empty() && keywords.is_empty() =>
        {
            let ExprKind::Name(k) = &elts[0].kind else { return None; };
            let ExprKind::Attribute { value, attr } = &func.kind else { return None; };
            let ExprKind::Name(d) = &value.kind else { return None; };
            if attr == "items" && ctx.lookup_var(d).as_ref().is_some_and(is_dict) { Some((d.as_str(), k.clone())) } else { None }
        }
        _ => None,
    }
}

fn strip_mutable_facts(ctx: &mut CheckContext)
{
    let keep: HashSet<String> = ctx.flow.facts.var_types_iter().map(|(k, _)| k.clone())
        .filter(|k| ctx.scopes.lookup(ctx.scope, k).is_some_and(|s| s.kind == SymbolKind::Const)).collect();
    let drop: Vec<String> = ctx.flow.facts.var_types_iter().map(|(k, _)| k.clone()).filter(|k| !keep.contains(k)).collect();
    for k in drop { ctx.flow.facts.remove_var_type(&k); }
    ctx.flow.facts.clear_dict_keys(); ctx.flow.facts.clear_excluded_int();
}

fn bind_comp_gens(gens: &[Comprehension], is_gen: bool, ctx: &mut CheckContext) -> (ScopeId, NarrowFacts, NarrowFacts, HashSet<String>)
{
    let (prev_scope, prev_facts, prev_unassigned) = (ctx.scope, ctx.flow.facts.clone(), ctx.flow.unassigned.clone());
    let mut after_first = prev_facts.clone();
    ctx.scope = ctx.child_scope();
    for (idx, gen) in gens.iter().enumerate()
    {
        if gen.is_async && !ctx.in_async { ctx.expr_error(&gen.iter, "TY204", "'async for' comprehension outside async function"); }
        let iter_t = check_expr(&gen.iter, ctx, None);
        if is_gen && idx == 0 { after_first = ctx.flow.facts.clone(); strip_mutable_facts(ctx); }
        let elem_t = if gen.is_async { crate::analysis::expr::runtime_checks::async_iter_elem_type(&iter_t, &gen.iter, ctx) } else { iter_elem_type(&iter_t, &gen.iter, ctx) };
        bind_comp_target(&gen.target, &elem_t, &gen.iter, ctx);
        if let Some((dname, k)) = extract_dict_loop_key(&gen.target, &gen.iter, &iter_t, ctx) { ctx.flow.facts.record_dict_key(dname.to_string(), format!("name:{k}")); }
        for cond in &gen.ifs
        {
            if crate::analysis::decls::gen_check::expr_has_yield(cond) { ctx.expr_error(cond, "TY204", "'yield' inside comprehension"); }
            check_expr(cond, ctx, None);
            let (t_f, _) = crate::analysis::narrowing::extract_narrowing_ctx(cond, ctx);
            ctx.flow.facts = combine_facts(&ctx.flow.facts, &t_f);
        }
    }
    (prev_scope, prev_facts, after_first, prev_unassigned)
}

fn bind_comp_target(target: &Expr, elem_t: &TType, iter_expr: &Expr, ctx: &mut CheckContext)
{
    let (line, col) = (target.span.line, target.span.col);
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            ctx.flow.unassigned.remove(id);
            ctx.flow.facts.invalidate_var(id);
            ctx.scopes.redefine(ctx.scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false));
        }
        ExprKind::Subscript { .. } | ExprKind::Attribute { .. } => assign_target_val(target, elem_t, iter_expr, target.span, ctx),
        ExprKind::Starred(inner) => bind_comp_target(inner, &TType::List(Box::new(elem_t.clone())), iter_expr, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len() { for (sub, st) in elts.iter().zip(elems.iter()) { bind_comp_target(sub, st, iter_expr, ctx); } return; }
            }
            let u = match &res
            {
                TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e) => (**e).clone(),
                TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()),
                _ => TType::Unknown,
            };
            for sub in elts { bind_comp_target(sub, &u, iter_expr, ctx); }
        }
        _ => {}
    }
}

fn collect_comp_targets(gens: &[Comprehension]) -> HashSet<String>
{
    let mut out = HashSet::new();
    for g in gens { crate::analysis::scope::checks::collect_target_names(&g.target, &mut out); }
    out
}

/// Check list, set, and generator comprehension expressions (`#28`, `#38`, `#51`, `#146`).
pub(crate) fn check_comp(elt: &Expr, gens: &[Comprehension], kind: CompKind, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let (is_gen, targets) = (matches!(kind, CompKind::Gen), collect_comp_targets(gens));
    let (prev_scope, prev_facts, after_first, prev_unassigned) = bind_comp_gens(gens, is_gen, ctx);
    let elt_exp = extract_seq_expected(expected, matches!(kind, CompKind::List), matches!(kind, CompKind::Set), &ctx.type_env);
    if crate::analysis::decls::gen_check::expr_has_yield(elt) { ctx.expr_error(elt, "TY204", "'yield' inside comprehension"); }
    let elt_t = check_expr(elt, ctx, elt_exp.as_ref());
    let next_facts = if is_gen { prev_facts.restore_after_comp(&after_first, &targets) } else { prev_facts.restore_after_comp(&ctx.flow.facts, &targets) };
    ctx.scope = prev_scope; ctx.flow.facts = next_facts; ctx.flow.unassigned = prev_unassigned;
    let final_elt = match (kind, &elt_exp) { (CompKind::List | CompKind::Set, Some(ee)) if is_assignable(&elt_t, ee, &ctx.type_env) => ee.clone(), _ => elt_t };
    match kind
    {
        CompKind::List => TType::List(Box::new(final_elt)),
        CompKind::Set => { if !matches!(final_elt, TType::Never) && !is_hashable(&final_elt, &ctx.type_env) { ctx.expr_error(elt, "TY204", format!("Unhashable set element type '{}'", format_type(&final_elt))); } crate::analysis::effects::invalidate_nested_dunders(&final_elt, &["__hash__", "__eq__"], ctx); TType::Set(Box::new(final_elt)) }
        CompKind::Gen => { let is_ag = gens.iter().any(|g| g.is_async) || crate::analysis::decls::gen_check::expr_has_await(elt) || gens.iter().enumerate().any(|(i, g)| (i > 0 && crate::analysis::decls::gen_check::expr_has_await(&g.iter)) || g.ifs.iter().any(crate::analysis::decls::gen_check::expr_has_await)); if is_ag { TType::AsyncGenerator(Box::new((final_elt, TType::none()))) } else { TType::Iterator(Box::new(final_elt)) } }
    }
}

/// Check dictionary comprehension expressions (`#38`, `#51`).
pub(crate) fn check_dict_comp(key: &Expr, val: &Expr, gens: &[Comprehension], ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let targets = collect_comp_targets(gens);
    let (prev_scope, prev_facts, _, prev_unassigned) = bind_comp_gens(gens, false, ctx);
    let kv_exp = extract_dict_expected(expected, &ctx.type_env);
    if crate::analysis::decls::gen_check::expr_has_yield(key) { ctx.expr_error(key, "TY204", "'yield' inside comprehension"); }
    if crate::analysis::decls::gen_check::expr_has_yield(val) { ctx.expr_error(val, "TY204", "'yield' inside comprehension"); }
    let kt = check_expr(key, ctx, kv_exp.as_ref().map(|(k, _)| k));
    let vt = check_expr(val, ctx, kv_exp.as_ref().map(|(_, v)| v));
    let next_facts = prev_facts.restore_after_comp(&ctx.flow.facts, &targets);
    ctx.scope = prev_scope; ctx.flow.facts = next_facts; ctx.flow.unassigned = prev_unassigned;
    if !matches!(kt, TType::Never) && !is_hashable(&kt, &ctx.type_env)
    {
        ctx.expr_error(key, "TY204", format!("Unhashable dict key type '{}'", format_type(&kt)));
    }
    crate::analysis::effects::invalidate_nested_dunders(&kt, &["__hash__", "__eq__"], ctx);
    if let Some((ek, ev)) = kv_exp
    {
        if is_assignable(&kt, &ek, &ctx.type_env) && is_assignable(&vt, &ev, &ctx.type_env)
        {
            return TType::Dict(Box::new(ek), Box::new(ev));
        }
    }
    TType::Dict(Box::new(kt), Box::new(vt))
}

/// Check walrus assignment expression `target := value` (`#63`, `#221`).
pub(crate) fn check_named_expr(target: &str, value: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let is_local = ctx.in_func && !ctx.fn_explicit_outer.contains(target);
    let existing = if is_local { ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, target).cloned() }
    else { ctx.scopes.lookup(ctx.scope, target).cloned() };
    if let Some(sym) = existing
    {
        if !matches!(sym.kind, SymbolKind::Let | SymbolKind::Param)
        {
            ctx.span_error(expr.span, "TY203", format!("Cannot reassign/rebind constant or declaration '{target}'"));
            check_expr(value, ctx, None); return TType::Never;
        }
        let vt = check_expr(value, ctx, Some(&sym.ty));
        if !is_assignable(&vt, &sym.ty, &ctx.type_env) { ctx.expr_error(value, "TY204", format!("Cannot assign '{}' to '{target}' ({})", format_type(&vt), format_type(&sym.ty))); }
        ctx.on_var_write(target, &sym.ty, &vt, None);
        return vt;
    }
    if !is_local && !check_not_const_rebind(target, expr.span, ctx) { check_expr(value, ctx, None); return TType::Never; }
    let vt = check_expr(value, ctx, None);
    ctx.scopes.define(ctx.fn_scope, Symbol::new(target, vt.clone(), SymbolKind::Let, expr.span.line, expr.span.col, false));
    if !ctx.in_func { ctx.runtime_defined.insert(target.to_string()); }
    vt
}
