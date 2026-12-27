//! Comprehension checking (list, set, generator, dict comprehensions) for Tython.

use std::collections::HashSet;

use crate::analysis::_assign_check::assign_target_val;
use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::_flow_merge::narrow_assigned_type;
use crate::analysis::_scope_checks::check_not_const_rebind;
use crate::analysis::builtins::is_hashable;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::{combine_facts, drop_var_facts, NarrowFacts};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::syntax::ast::{Comprehension, Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

pub(crate) use crate::analysis::_lambda_check::check_lambda;

/// Kind of non-dict comprehension (`list`, `set`, or `generator`).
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

fn bind_comp_gens(gens: &[Comprehension], ctx: &mut CheckContext) -> (ScopeId, NarrowFacts, HashSet<String>)
{
    let (prev_scope, prev_facts, prev_unassigned) = (ctx.scope, ctx.facts.clone(), ctx.unassigned.clone());
    ctx.scope = ctx.child_scope();
    for gen in gens
    {
        let iter_t = check_expr(&gen.iter, ctx, None);
        let elem_t = iter_elem_type(&iter_t, &gen.iter, ctx);
        bind_comp_target(&gen.target, &elem_t, &gen.iter, ctx);
        if let Some((dname, k)) = extract_dict_loop_key(&gen.target, &gen.iter, &iter_t, ctx)
        {
            ctx.facts.dict_keys.entry(dname.to_string()).or_default().insert(format!("name:{k}"));
        }
        for cond in &gen.ifs
        {
            check_expr(cond, ctx, None);
            let (t_f, _) = crate::analysis::narrowing::extract_narrowing_ctx(cond, ctx);
            ctx.facts = combine_facts(&ctx.facts, &t_f);
        }
    }
    (prev_scope, prev_facts, prev_unassigned)
}

fn bind_comp_target(target: &Expr, elem_t: &TType, iter_expr: &Expr, ctx: &mut CheckContext)
{
    let (line, col) = (target.span.line, target.span.col);
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            ctx.unassigned.remove(id);
            ctx.facts = drop_var_facts(&ctx.facts, id);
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

fn restore_comp_facts(mut prev: NarrowFacts, after: &NarrowFacts, comp_targets: &HashSet<String>) -> NarrowFacts
{
    let mut kept_dk = std::collections::HashMap::new();
    for (d, pks) in prev.dict_keys
    {
        if let Some(aks) = after.dict_keys.get(&d)
        {
            let inter: std::collections::BTreeSet<String> = pks.intersection(aks).cloned().collect();
            if !inter.is_empty() { kept_dk.insert(d, inter); }
        }
    }
    prev.dict_keys = kept_dk;
    prev.var_types.retain(|k, t|
    {
        if comp_targets.contains(k) { return true; }
        let Some(at) = after.var_types.get(k) else { return false; };
        if at != t { *t = make_union(vec![t.clone(), at.clone()]); }
        true
    });
    prev
}

fn collect_comp_targets(gens: &[Comprehension]) -> HashSet<String> { let mut out = HashSet::new(); for g in gens { crate::analysis::_scope_checks::collect_target_names(&g.target, &mut out); } out }

/// Check list, set, and generator comprehension expressions (`#28`, `#38`, `#51`, `#146`).
pub(crate) fn check_comp(elt: &Expr, gens: &[Comprehension], kind: CompKind, ctx: &mut CheckContext) -> TType
{
    let targets = collect_comp_targets(gens);
    let (prev_scope, prev_facts, prev_unassigned) = bind_comp_gens(gens, ctx);
    let elt_t = check_expr(elt, ctx, None);
    let next_facts = restore_comp_facts(prev_facts, &ctx.facts, &targets);
    ctx.scope = prev_scope;
    ctx.facts = next_facts;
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
            crate::analysis::_implicit_inval::invalidate_nested_dunders(&elt_t, &["__hash__", "__eq__"], ctx);
            TType::Set(Box::new(elt_t))
        }
        CompKind::Gen => TType::Iterator(Box::new(elt_t)),
    }
}

/// Check dictionary comprehension expressions (`#38`, `#51`).
pub(crate) fn check_dict_comp(key: &Expr, val: &Expr, gens: &[Comprehension], ctx: &mut CheckContext) -> TType
{
    let targets = collect_comp_targets(gens);
    let (prev_scope, prev_facts, prev_unassigned) = bind_comp_gens(gens, ctx);
    let kt = check_expr(key, ctx, None);
    let vt = check_expr(val, ctx, None);
    let next_facts = restore_comp_facts(prev_facts, &ctx.facts, &targets);
    ctx.scope = prev_scope;
    ctx.facts = next_facts;
    ctx.unassigned = prev_unassigned;
    if !matches!(kt, TType::Never) && !is_hashable(&kt, &ctx.type_env)
    {
        ctx.expr_error(key, "TY204", format!("Unhashable dict key type '{}'", format_type(&kt)));
    }
    crate::analysis::_implicit_inval::invalidate_nested_dunders(&kt, &["__hash__", "__eq__"], ctx);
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
        ctx.unassigned.remove(target);
        ctx.facts = drop_var_facts(&ctx.facts, target);
        if let Some(nt) = narrow_assigned_type(&sym.ty, &vt, &ctx.type_env) { ctx.facts.var_types.insert(target.to_string(), nt); }
        return vt;
    }
    if !is_local && !check_not_const_rebind(target, expr.span, ctx) { check_expr(value, ctx, None); return TType::Never; }
    let vt = check_expr(value, ctx, None);
    ctx.scopes.define(ctx.fn_scope, Symbol::new(target, vt.clone(), SymbolKind::Let, expr.span.line, expr.span.col, false));
    if !ctx.in_func { ctx.runtime_defined.insert(target.to_string()); }
    vt
}
