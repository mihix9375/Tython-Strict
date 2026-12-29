//! Implicit dunder hook recording (for `dep_order`) and call-site hook invalidation helpers.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::stmt::assign_sub::aug_binop;
use crate::analysis::expr::dunders::binop_dunders;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::effects::catalog::visit_expr_implicit_dunders;
use crate::analysis::effects::invalidate::{
    invalidate_all_nl_gl, invalidate_call, invalidate_dunders, invalidate_member_on_facts,
    record_writes, split_ctx, EffectEnv,
};
use crate::analysis::effects::type_walk::{dict_var_may_alias, is_eager_builtin_iter_arg};
use crate::analysis::flow::NarrowFacts;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::token::Span;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

fn class_of_expr<'a>(e: &'a Expr, top: &'a HashSet<String>, cls_ctx: Option<&'a str>, pc: &'a HashMap<String, String>) -> Option<&'a str>
{
    match &e.kind
    {
        ExprKind::Name(n) if n == "self" => cls_ctx,
        ExprKind::Name(n) => pc.get(n).map(String::as_str).filter(|c| top.contains(*c)),
        ExprKind::Call { func, .. } => match &func.kind { ExprKind::Name(cn) if top.contains(cn) => Some(cn.as_str()), _ => None },
        _ => None,
    }
}

fn add_hooks(e: &Expr, ds: &[&str], top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    if let Some(cn) = class_of_expr(e, top, cls_ctx, pc) { for d in ds { out.insert(format!("{cn}.{d}")); } }
}

pub(crate) fn record_truthy_hooks(e: &Expr, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    add_hooks(e, &["__bool__", "__len__"], top, cls_ctx, pc, out);
}

pub(crate) fn record_iter_hooks(e: &Expr, is_async: bool, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    add_hooks(e, if is_async { &["__aiter__", "__anext__"] } else { &["__iter__", "__next__"] }, top, cls_ctx, pc, out);
}

pub(crate) fn record_cm_hooks(e: &Expr, is_async: bool, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    add_hooks(e, if is_async { &["__aenter__", "__aexit__"] } else { &["__enter__", "__exit__"] }, top, cls_ctx, pc, out);
}

pub(crate) fn record_aug_dunder_refs(target: &Expr, op: &str, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    if let Some((fwd, _)) = aug_binop(op).and_then(binop_dunders)
    {
        let ip = format!("__i{}", &fwd[2..]);
        add_hooks(target, &[ip.as_str(), fwd], top, cls_ctx, pc, out);
    }
}

pub(crate) fn record_expr_dunder_refs(e: &Expr, locals: &HashSet<String>, top: &HashSet<String>, cls_ctx: Option<&str>, pc: &HashMap<String, String>, out: &mut HashSet<String>)
{
    visit_expr_implicit_dunders(e, &|n| locals.contains(n), &mut |sub, ds, _| { add_hooks(sub, ds, top, cls_ctx, pc, out); false });
}

pub(crate) fn invalidate_iter(ty: &TType, iter_expr: &Expr, is_async: bool, ctx: &mut CheckContext)
{
    let res = resolve_type(ty, &ctx.type_env);
    let (it_m, nx_m) = if is_async { ("__aiter__", "__anext__") } else { ("__iter__", "__next__") };
    match &res
    {
        TType::Union(ms) => for m in ms { invalidate_iter(m, iter_expr, is_async, ctx); },
        TType::Class(_) =>
        {
            invalidate_dunders(&res, &[it_m], ctx);
            if let Some(m) = collect_class_bundle(&res, &ctx.type_env).methods.get(it_m)
            {
                let ret = resolve_type(&m.ret, &ctx.type_env);
                if matches!(ret, TType::Class(_) | TType::Interface(_)) { invalidate_dunders(&ret, &[nx_m], ctx); }
            }
        }
        TType::Interface(_) => invalidate_dunders(&res, &[it_m], ctx),
        TType::Iterator(_) | TType::Iterable(_) =>
            if !is_eager_builtin_iter_arg(iter_expr, &EffectEnv::from_ctx(ctx)) { invalidate_all_nl_gl(ctx); },
        _ => {}
    }
}

fn is_pure_stdlib_cm(c_name: &str, env: &EffectEnv<'_>) -> bool
{
    matches!(
        c_name,
        "TextIOWrapper" | "BufferedIOBase" | "StringIO" | "BytesIO" | "IOBase"
            | "BufferedReader" | "BufferedWriter" | "Lock" | "RLock"
            | "Semaphore" | "BoundedSemaphore" | "Condition" | "Connection"
    ) && !env.module_deps.class_bases.contains_key(c_name) && !env.closure_flow.local_classes.contains(c_name)
}

pub(crate) fn invalidate_cm_hook(recv_t: &TType, hook: &str, facts: &mut NarrowFacts, env: &EffectEnv<'_>) -> Vec<String>
{
    match resolve_type(recv_t, env.type_env)
    {
        TType::Class(c) if !is_pure_stdlib_cm(&c.name, env) =>
            invalidate_member_on_facts(&TType::Class(c), hook, facts, env),
        TType::Interface(_) => invalidate_member_on_facts(recv_t, hook, facts, env),
        TType::Union(ms) => ms.into_iter().flat_map(|m| invalidate_cm_hook(&m, hook, facts, env)).collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn invalidate_cm_enter(recv_t: &TType, hook: &str, ctx: &mut CheckContext)
{
    let (env, flow, frames) = split_ctx(ctx);
    let dropped = invalidate_cm_hook(recv_t, hook, &mut flow.facts, &env);
    record_writes(frames, dropped);
}

pub(crate) fn invalidate_decorator(dec: &Expr, ctx: &mut CheckContext)
{
    invalidate_call(dec, &[], &[], dec.span, ctx);
}

pub(crate) fn invalidate_dict_alias(cont_ty: &TType, cont_expr: &Expr, ctx: &mut CheckContext)
{
    let (env, flow, _) = split_ctx(ctx);
    let dnames = flow.facts.dict_names();
    for d in dnames { if dict_var_may_alias(cont_ty, cont_expr, &d, &env) { flow.facts.remove_dict(&d); } }
}

/// Emit `TY202` if calling a nested closure transitively reads an unassigned outer variable.
pub(crate) fn check_closure_unbound_reads(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    if ctx.closure_flow.closure_reads.is_empty() || ctx.flow.unassigned.is_empty() { return; }
    let (mut vis, mut q) = (HashSet::new(), VecDeque::new());
    for e in std::iter::once(func).chain(args.iter()).chain(keywords.iter().map(|(_, v)| v))
    {
        if let ExprKind::Name(n) = &e.kind { let r = ctx.resolve_fn_alias(n); if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); } }
    }
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        let unb: Vec<String> = ctx.closure_flow.closure_reads.get(&cur).map(|rs| rs.iter().filter(|v| ctx.flow.unassigned.contains(*v)).cloned().collect()).unwrap_or_default();
        for v in unb { ctx.span_error(span, "TY202", format!("Closure '{cur}' reads variable '{v}' which may be unbound")); }
        if let Some(cs) = ctx.closure_flow.nested_calls.get(&cur) { for c in cs { let r = ctx.resolve_fn_alias(c); if ctx.closure_flow.knows_nested(r) { q.push_back(r.to_string()); } } }
    }
}
