//! Per-dict mutation checks, precise `nonlocal`/global call invalidation, and closure unbound read checks (`#222`, `#224`, `#225`, `#227`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_closure_flow::{merge_write_kind, WriteValKind};
use crate::analysis::_cmp_check::is_key_preserving_call;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::subtyping::is_assignable;
use crate::types::typesys::TType;

/// Return `true` if `expr` directly exposes `name` (not merely indexing `name[k]`) (`#222`).
pub(crate) fn expr_exposes_name(expr: &Expr, name: &str) -> bool
{
    match &expr.kind
    {
        ExprKind::Name(n) => n == name,
        ExprKind::Subscript { value, slice } =>
        {
            let idx_hit = match slice.as_ref()
            {
                SubscriptSlice::Index(i) => expr_exposes_name(i, name),
                SubscriptSlice::Slice { lower, upper, step } => [lower, upper, step].into_iter().flatten().any(|p| expr_exposes_name(p, name)),
            };
            idx_hit || (!matches!(&value.kind, ExprKind::Name(n) if n == name) && expr_exposes_name(value, name))
        }
        ExprKind::Tuple(es) | ExprKind::List(es) | ExprKind::Set(es) | ExprKind::BoolOp { values: es, .. } => es.iter().any(|e| expr_exposes_name(e, name)),
        ExprKind::Dict(es) => es.iter().any(|(k, v)| k.as_ref().is_some_and(|ke| expr_exposes_name(ke, name)) || expr_exposes_name(v, name)),
        ExprKind::Starred(i) | ExprKind::NamedExpr { value: i, .. } => expr_exposes_name(i, name),
        ExprKind::IfExp { body, orelse, .. } => expr_exposes_name(body, name) || expr_exposes_name(orelse, name),
        _ => false,
    }
}

/// Return `true` if calling `func(*args, **keywords)` may remove keys from `dname` (`#222`).
pub(crate) fn call_may_mutate_dict(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], dname: &str, ctx: &CheckContext) -> bool
{
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if expr_exposes_name(value, dname) && matches!(attr.as_str(), "pop" | "clear" | "popitem") { return true; }
    }
    if is_key_preserving_call(func, keywords, ctx) { return false; }
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if expr_exposes_name(value, dname) && !matches!(attr.as_str(), "get" | "keys" | "values" | "items" | "copy" | "update") { return true; }
    }
    if args.iter().any(|a| expr_exposes_name(a, dname)) || keywords.iter().any(|(_, v)| expr_exposes_name(v, dname)) { return true; }
    if ctx.in_func && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, dname).is_some()
    {
        return ctx.closure_flow.captured_vars.contains(dname);
    }
    let ExprKind::Name(fn_n) = &func.kind else { return true; };
    if !ctx.module_deps.fn_deps.contains_key(fn_n) { return true; }
    let (mut vis, mut q) = (HashSet::new(), VecDeque::from([fn_n.clone()]));
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        if let Some(ds) = ctx.module_deps.fn_deps.get(&cur)
        {
            for d in ds { if d == dname { return true; } if ctx.module_deps.fn_deps.contains_key(d) { q.push_back(d.clone()); } }
        }
    }
    false
}

/// Return `true` if any call inside `expr` may remove keys from `dname` (`#222`).
pub(crate) fn expr_may_mutate_dict_in_ctx(expr: &Expr, dname: &str, ctx: &CheckContext) -> bool
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Call { func, args, keywords } =>
            {
                if call_may_mutate_dict(func, args, keywords, dname, ctx) { return true; }
                stack.push(func); stack.extend(args.iter());
                for (_, v) in keywords { stack.push(v); }
            }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::Unary { operand, .. } | ExprKind::NamedExpr { value: operand, .. } | ExprKind::Starred(operand) => stack.push(operand),
            ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
            ExprKind::Subscript { value, slice } =>
            {
                stack.push(value);
                match slice.as_ref() { SubscriptSlice::Index(i) => stack.push(i), SubscriptSlice::Slice { lower, upper, step } => stack.extend([lower, upper, step].into_iter().flatten().map(Box::as_ref)) }
            }
            _ => {}
        }
    }
    false
}

/// Apply precise `nonlocal`/global invalidation and closure unbound checks at a call site (`#224`, `#225`, `#227`).
pub(crate) fn invalidate_call_vars_full(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    check_closure_unbound_reads(func, args, keywords, span, ctx);
    let (mut nl_entries, mut gl_entries, mut unknown_cb) = (Vec::new(), Vec::new(), false);
    if let ExprKind::Name(n) = &func.kind
    {
        if ctx.closure_flow.knows_nested(n) { nl_entries.push(ctx.closure_flow.resolve_alias(n).to_string()); }
        else if ctx.module_deps.fn_deps.contains_key(n) { gl_entries.push(n.clone()); }
        else if ctx.scopes.lookup(ctx.scope, n).is_some() { unknown_cb = true; }
    }
    else if !is_key_preserving_call(func, keywords, ctx) { unknown_cb = true; }
    for e in args.iter().chain(keywords.iter().map(|(_, v)| v))
    {
        if let ExprKind::Name(n) = &e.kind
        {
            if ctx.closure_flow.knows_nested(n) { nl_entries.push(ctx.closure_flow.resolve_alias(n).to_string()); }
            else if ctx.module_deps.fn_deps.contains_key(n) { gl_entries.push(n.clone()); }
        }
    }
    apply_nl_inval(&nl_entries, unknown_cb, ctx);
    apply_gl_inval(&gl_entries, unknown_cb, ctx);
}

fn apply_nl_inval(entries: &[String], all: bool, ctx: &mut CheckContext)
{
    let mut writes: HashMap<String, WriteValKind> = HashMap::new();
    if all { for m in ctx.closure_flow.nonlocal_writers.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    else
    {
        let (mut vis, mut q) = (HashSet::new(), entries.iter().cloned().collect::<VecDeque<_>>());
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            if let Some(m) = ctx.closure_flow.nonlocal_writers.get(&cur) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(cs) = ctx.closure_flow.nested_calls.get(&cur) { for c in cs { let r = ctx.closure_flow.resolve_alias(c); if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); } } }
        }
    }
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