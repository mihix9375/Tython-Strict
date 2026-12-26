//! Precise `nonlocal`/global call invalidation and closure unbound read checks (`#224`, `#225`, `#227`, `#252`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_closure_flow::{merge_write_kind, WriteValKind};
use crate::analysis::_cmp_check::is_key_preserving_call;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::token::Span;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::TType;

fn is_callable_sym(name: &str, has_cls_gl: bool, ctx: &CheckContext) -> bool
{
    ctx.scopes.lookup(ctx.scope, name).is_some_and(|s| matches!(resolve_type(&s.ty, &ctx.type_env), TType::Func(_) | TType::Unknown | TType::Type(_)) || (has_cls_gl && matches!(resolve_type(&s.ty, &ctx.type_env), TType::Class(_) | TType::Interface(_))))
}

fn is_callable_expr(e: &Expr, ctx: &CheckContext) -> bool
{
    ctx.expr_types.get(&e.id).is_some_and(|t| matches!(resolve_type(t, &ctx.type_env), TType::Func(_) | TType::Unknown))
}

/// Apply precise `nonlocal`/global invalidation and closure unbound checks at a call site (`#224`, `#225`, `#227`, `#252`).
pub(crate) fn invalidate_call_vars_full(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    check_closure_unbound_reads(func, args, keywords, span, ctx);
    let (mut nl_entries, mut gl_entries, mut unknown_cb) = (Vec::new(), Vec::new(), false);
    if let ExprKind::Name(n) = &func.kind
    {
        if ctx.closure_flow.knows_nested(n) { nl_entries.push(ctx.closure_flow.resolve_alias(n).to_string()); }
        else if ctx.module_deps.fn_deps.contains_key(n) && (!ctx.in_func || ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, n).is_none()) { gl_entries.push(n.clone()); }
        else if ctx.scopes.lookup(ctx.scope, n).is_some() { unknown_cb = true; }
    }
    else if !is_key_preserving_call(func, keywords, ctx) { unknown_cb = true; }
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
    apply_nl_inval(&nl_entries, &mut gl_entries, &mut unknown_cb, ctx);
    apply_gl_inval(&gl_entries, unknown_cb, ctx);
}

fn apply_nl_inval(entries: &[String], gl: &mut Vec<String>, all: &mut bool, ctx: &mut CheckContext)
{
    let has_cls_gl = ctx.module_deps.fn_global_writes.keys().any(|k| k.contains('.'));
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
                    else if ctx.module_deps.fn_deps.contains_key(c) && (!ctx.in_func || ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, c).is_none()) { gl.push(c.clone()); }
                    else if is_callable_sym(c, has_cls_gl, ctx) { *all = true; break; }
                }
            }
            if *all { break; }
        }
    }
    if *all { for m in ctx.closure_flow.nonlocal_writers.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    drop_incompatible_writes(writes, ctx);
}

fn apply_gl_inval(entries: &[String], all: bool, ctx: &mut CheckContext)
{
    if ctx.module_deps.global_mutated.is_empty() { return; }
    let mut writes: HashMap<String, WriteValKind> = HashMap::new();
    if all { for m in ctx.module_deps.fn_global_writes.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    else
    {
        let (mut vis, mut q) = (HashSet::new(), entries.iter().cloned().collect::<VecDeque<_>>());
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            if let Some(m) = ctx.module_deps.fn_global_writes.get(&cur) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(ds) = ctx.module_deps.fn_deps.get(&cur) { for d in ds { if ctx.module_deps.fn_deps.contains_key(d) { q.push_back(d.clone()); } } }
        }
    }
    drop_incompatible_writes(writes, ctx);
}

fn drop_incompatible_writes(writes: HashMap<String, WriteValKind>, ctx: &mut CheckContext)
{
    for (v, wk) in writes
    {
        let keep = match wk
        {
            WriteValKind::Prim(p) => ctx.facts.var_types.get(&v).is_some_and(|cur| is_assignable(&TType::Primitive(p), cur, &ctx.type_env)),
            WriteValKind::Any => false,
        };
        if !keep { ctx.facts.var_types.remove(&v); ctx.record_loop_write(&v); }
    }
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