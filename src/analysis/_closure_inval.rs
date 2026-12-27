//! Precise `nonlocal`/global call invalidation and closure unbound read checks (`#224`, `#225`, `#227`, `#252`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_call_inval_ext::is_key_preserving_call;
use crate::analysis::_closure_flow::{merge_write_kind, WriteValKind};
use crate::analysis::_order_check::find_dep_key;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::token::Span;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::TType;

fn type_may_hold_callable(ty: &TType, has_cls_gl: bool, env: &TypeEnv, seen: &mut HashSet<String>) -> bool
{
    match resolve_type(ty, env)
    {
        TType::Func(_) | TType::Unknown => true,
        TType::Class(c) => has_cls_gl && seen.insert(c.name),
        TType::Interface(_) => has_cls_gl,
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e) | TType::Iterator(e) | TType::DictView(e) =>
            type_may_hold_callable(&e, has_cls_gl, env, seen),
        TType::Dict(k, v) => type_may_hold_callable(&k, has_cls_gl, env, seen) || type_may_hold_callable(&v, has_cls_gl, env, seen),
        TType::Mapping(kv) => type_may_hold_callable(&kv.0, has_cls_gl, env, seen) || type_may_hold_callable(&kv.1, has_cls_gl, env, seen),
        TType::Tuple { elems, .. } | TType::Union(elems) => elems.iter().any(|e| type_may_hold_callable(e, has_cls_gl, env, seen)),
        TType::TypedDict(s) => s.fields.iter().any(|f| type_may_hold_callable(&f.ty, has_cls_gl, env, seen)),
        _ => false,
    }
}

fn is_callable_expr(e: &Expr, ctx: &CheckContext) -> bool
{
    ctx.expr_types.get(&e.id).is_some_and(|t| matches!(resolve_type(t, &ctx.type_env), TType::Func(_) | TType::Unknown))
}

fn handle_sym_ref(n: &str, has_cls_gl: bool, gl: &mut Vec<String>, all: &mut bool, ctx: &CheckContext)
{
    let is_local = ctx.in_func && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, n).is_some();
    if !is_local && ctx.module_deps.fn_deps.contains_key(n) { gl.push(n.to_string()); return; }
    let Some(s) = ctx.scopes.lookup(ctx.scope, n) else { return; };
    if let TType::Type(inner) = resolve_type(&s.ty, &ctx.type_env)
    {
        if let TType::Class(cls) = resolve_type(&inner, &ctx.type_env)
        {
            if is_local || !crate::analysis::_order_extra::is_fully_local_class(&cls.name, &ctx.module_deps) { *all = true; }
            else { for h in ["__init__", "__post_init__"] { if let Some(k) = find_dep_key(&format!("{}.{h}", cls.name), &ctx.module_deps) { gl.push(k); } } }
            return;
        }
    }
    if type_may_hold_callable(&s.ty, has_cls_gl, &ctx.type_env, &mut HashSet::new()) { *all = true; }
}

/// Compute `nonlocal`/global invalidations on an arbitrary `var_types` map (`#224`, `#225`, `#252`).
pub(crate) fn invalidate_call_vars_on_facts(
    func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    var_types: &mut HashMap<String, TType>, ctx: &CheckContext,
) -> Vec<String>
{
    let has_cls_gl = ctx.module_deps.fn_global_writes.keys().any(|k| k.contains('.'));
    let (mut nl_entries, mut gl_entries, mut unknown_cb) = (Vec::new(), Vec::new(), false);
    if let ExprKind::Name(n) = &func.kind
    {
        if ctx.closure_flow.knows_nested(n) { nl_entries.push(ctx.closure_flow.resolve_alias(n).to_string()); }
        else if ctx.scopes.lookup(ctx.scope, n).is_some() { handle_sym_ref(n, has_cls_gl, &mut gl_entries, &mut unknown_cb, ctx); }
        else if !is_key_preserving_call(func, args, keywords, ctx) { unknown_cb = true; }
    }
    else if !is_key_preserving_call(func, args, keywords, ctx) { unknown_cb = true; }
    for e in args.iter().chain(keywords.iter().map(|(_, v)| v))
    {
        if let ExprKind::Name(n) = &e.kind
        {
            if ctx.closure_flow.knows_nested(n) { nl_entries.push(ctx.closure_flow.resolve_alias(n).to_string()); }
            else if ctx.module_deps.fn_deps.contains_key(n) && (!ctx.in_func || ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, n).is_none()) { gl_entries.push(n.clone()); }
            else if is_callable_expr(e, ctx) { unknown_cb = true; }
        }
        else if matches!(&e.kind, ExprKind::Lambda { .. }) || is_callable_expr(e, ctx) { unknown_cb = true; }
    }
    let mut dropped = apply_nl_inval(&nl_entries, &mut gl_entries, &mut unknown_cb, has_cls_gl, var_types, ctx);
    dropped.extend(apply_gl_inval_on_facts(&gl_entries, unknown_cb, var_types, ctx));
    dropped
}

/// Conservatively drop all dict keys and incompatible `nonlocal`/global vars (e.g. lazy iterator consumption).
pub(crate) fn invalidate_all_nl_gl(ctx: &mut CheckContext)
{
    ctx.facts.dict_keys.clear(); ctx.facts.excluded_int.clear();
    let mut vt = std::mem::take(&mut ctx.facts.var_types);
    let mut dropped = apply_nl_inval(&[], &mut Vec::new(), &mut true, true, &mut vt, ctx);
    dropped.extend(apply_gl_inval_on_facts(&[], true, &mut vt, ctx));
    ctx.facts.var_types = vt;
    for v in dropped { ctx.facts.excluded_int.remove(&v); ctx.record_loop_write(&v); }
}

/// Apply precise `nonlocal`/global invalidation and closure unbound checks at a call site (`#224`, `#225`, `#227`, `#252`).
pub(crate) fn invalidate_call_vars_full(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    check_closure_unbound_reads(func, args, keywords, span, ctx);
    let mut vt = std::mem::take(&mut ctx.facts.var_types);
    let dropped = invalidate_call_vars_on_facts(func, args, keywords, &mut vt, ctx);
    ctx.facts.var_types = vt;
    for v in dropped { ctx.facts.excluded_int.remove(&v); ctx.record_loop_write(&v); }
}

fn apply_nl_inval(entries: &[String], gl: &mut Vec<String>, all: &mut bool, has_cls_gl: bool, var_types: &mut HashMap<String, TType>, ctx: &CheckContext) -> Vec<String>
{
    let mut writes: HashMap<String, WriteValKind> = HashMap::new();
    if !*all
    {
        let (mut vis, mut q) = (HashSet::new(), entries.iter().cloned().collect::<VecDeque<_>>());
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            if let Some(m) = ctx.closure_flow.nonlocal_writers.get(&cur) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(cs) = ctx.closure_flow.nested_calls.get(&cur)
            {
                for c in cs
                {
                    let r = ctx.closure_flow.resolve_alias(c);
                    if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); }
                    else { handle_sym_ref(c, has_cls_gl, gl, all, ctx); }
                }
            }
            if *all { break; }
        }
    }
    if *all { for m in ctx.closure_flow.nonlocal_writers.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    drop_incompatible_writes(writes, var_types, ctx)
}

/// Apply transitive module-`let` invalidation onto `var_types`, following `C.__init__` and inherited methods (`#225`, `#252`).
pub(crate) fn apply_gl_inval_on_facts(entries: &[String], mut all: bool, var_types: &mut HashMap<String, TType>, ctx: &CheckContext) -> Vec<String>
{
    if ctx.module_deps.global_mutated.is_empty() { return Vec::new(); }
    let mut writes: HashMap<String, WriteValKind> = HashMap::new();
    if !all
    {
        let mut q: VecDeque<String> = entries.iter().filter_map(|e| find_dep_key(e, &ctx.module_deps)).collect();
        let mut vis = HashSet::new();
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            if ctx.module_deps.fn_opaque_callers.contains(&cur) { all = true; break; }
            if let Some(m) = ctx.module_deps.fn_global_writes.get(&cur) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(ds) = ctx.module_deps.fn_deps.get(&cur)
            {
                for d in ds
                {
                    if let Some(k) = find_dep_key(d, &ctx.module_deps) { q.push_back(k); }
                    if let Some(ik) = find_dep_key(&format!("{d}.__init__"), &ctx.module_deps) { q.push_back(ik); }
                }
            }
        }
    }
    if all { for m in ctx.module_deps.fn_global_writes.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    drop_incompatible_writes(writes, var_types, ctx)
}

fn drop_incompatible_writes(writes: HashMap<String, WriteValKind>, var_types: &mut HashMap<String, TType>, ctx: &CheckContext) -> Vec<String>
{
    let mut dropped = Vec::new();
    for (v, wk) in writes
    {
        let keep = match wk
        {
            WriteValKind::Prim(p) => var_types.get(&v).is_some_and(|cur| is_assignable(&TType::Primitive(p), cur, &ctx.type_env)) && !(p == crate::types::typesys::Primitive::Int && ctx.facts.excluded_int.contains(&v)),
            WriteValKind::Any => false,
        };
        if !keep { var_types.remove(&v); dropped.push(v); }
    }
    dropped
}

/// Emit `TY202` if calling a nested closure transitively reads an unassigned outer variable (`#227`).
pub(crate) fn check_closure_unbound_reads(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    if ctx.closure_flow.closure_reads.is_empty() || ctx.unassigned.is_empty() { return; }
    let mut q = VecDeque::new();
    for e in std::iter::once(func).chain(args.iter()).chain(keywords.iter().map(|(_, v)| v))
    {
        if let ExprKind::Name(n) = &e.kind
        {
            let r = ctx.closure_flow.resolve_alias(n);
            if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); }
        }
    }
    let mut vis = HashSet::new();
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        let unb: Vec<String> = ctx.closure_flow.closure_reads.get(&cur)
            .map(|rs| rs.iter().filter(|v| ctx.unassigned.contains(*v)).cloned().collect())
            .unwrap_or_default();
        for v in unb { ctx.span_error(span, "TY202", format!("Closure '{cur}' reads variable '{v}' which may be unbound")); }
        if let Some(cs) = ctx.closure_flow.nested_calls.get(&cur)
        {
            for c in cs { let r = ctx.closure_flow.resolve_alias(c); if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); } }
        }
    }
}