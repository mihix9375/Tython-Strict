//! Call-site purity, dict-key mutation checks, and `nonlocal`/global invalidation.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::dep_order::{find_dep_key, ModuleDeps};
use crate::analysis::dep_order::global_writes::is_fully_local_class;
use crate::analysis::effects::catalog::{builtin_effect, container_method_effect, CallEffect};
use crate::analysis::effects::invalidate::{apply_writes, dep_may_mutate_any, EffectEnv};
use crate::analysis::effects::summary::{merge_write_kind, reachable_deps, WriteValKind};
use crate::analysis::effects::type_walk::{dict_var_may_alias, expr_exposes_name, is_eager_builtin_iter_arg, type_may_hold_callable, unwrap_iter_wrappers, visit_nested_nominal};
use crate::analysis::flow::NarrowFacts;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

fn resolve_alias<'a>(aliases: &'a HashMap<String, String>, mut name: &'a str) -> &'a str
{
    for _ in 0..8 { let Some(n) = aliases.get(name) else { break; }; name = n.as_str(); }
    name
}

fn is_top_local_cls(name: &str, env: &EffectEnv<'_>) -> bool { !env.closure_flow.local_classes.contains(name) && is_fully_local_class(name, env.module_deps) }
fn type_has_mut_dunder(t: &TType, dunders: &[&str], env: &EffectEnv<'_>) -> bool
{
    visit_nested_nominal(t, env.type_env, 0, &mut |nom| match nom
    {
        TType::Class(c) => { let b = collect_class_bundle(nom, env.type_env); dunders.iter().any(|d| b.methods.contains_key(*d) && (env.closure_flow.local_class_writers.contains_key(&format!("{}.{d}", c.name)) || find_dep_key(&format!("{}.{d}", c.name), env.module_deps).map_or(!is_top_local_cls(&c.name, env), |k| dep_may_mutate_any(&k, env.module_deps)))) }
        TType::Interface(_) => true, _ => false,
    })
}
fn elem_has_mut_dunder(a: &Expr, dunders: &[&str], env: &EffectEnv<'_>) -> bool
{
    unwrap_iter_wrappers(a, env).into_iter().any(|leaf| env.expr_types.get(&leaf.id).is_some_and(|t| match resolve_type(t, env.type_env)
    {
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e) => type_has_mut_dunder(&e, dunders, env),
        TType::Tuple { elems, .. } => elems.iter().any(|e| type_has_mut_dunder(e, dunders, env)),
        TType::Dict(k, _) => type_has_mut_dunder(&k, dunders, env), TType::Mapping(kv) => type_has_mut_dunder(&kv.0, dunders, env), _ => false,
    }))
}
fn arg_has_mut_dunder(a: &Expr, dunders: &[&str], env: &EffectEnv<'_>) -> bool { env.expr_types.get(&a.id).is_some_and(|t| type_has_mut_dunder(t, dunders, env)) }

/// Return `true` only if `func(*args, **keywords)` cannot mutate dict keys, globals, or nonlocals.
pub(crate) fn is_key_preserving_call(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &crate::analysis::check_ctx::CheckContext) -> bool
{
    is_key_preserving_env(func, args, keywords, &EffectEnv::from_ctx(ctx))
}

fn check_effect_pure(eff: CallEffect, recv: Option<&Expr>, args: &[Expr], keywords: &[(Option<String>, Expr)], env: &EffectEnv<'_>) -> bool
{
    match eff
    {
        CallEffect::Pure => true,
        CallEffect::ArgDunders(ds) => args.iter().chain(keywords.iter().map(|(_, v)| v)).all(|a| !arg_has_mut_dunder(a, ds, env)),
        CallEffect::IterConsume { elem_dunders } => keywords.is_empty() && args.iter().all(|a| is_eager_builtin_iter_arg(a, env) && (elem_dunders.is_empty() || !elem_has_mut_dunder(a, elem_dunders, env))),
        CallEffect::RecvElemOnly(ds) => recv.is_some_and(|v| !elem_has_mut_dunder(v, ds, env)),
        CallEffect::RecvAndArgDunders { recv: rd, arg, first_arg_only } =>
            recv.is_some_and(|v| !elem_has_mut_dunder(v, rd, env))
                && if first_arg_only { args.first().is_none_or(|a| !arg_has_mut_dunder(a, arg, env)) } else { args.iter().all(|a| !arg_has_mut_dunder(a, arg, env)) },
        _ => false,
    }
}

pub(super) fn is_key_preserving_env(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], env: &EffectEnv<'_>) -> bool
{
    match &func.kind
    {
        ExprKind::Name(n) if env.scopes.lookup(env.scope, n).is_none() => check_effect_pure(builtin_effect(n), None, args, keywords, env),
        ExprKind::Attribute { value, attr } => env.expr_types.get(&value.id).is_some_and(|rt|
            check_effect_pure(container_method_effect(&resolve_type(rt, env.type_env), attr, !keywords.is_empty()), Some(value), args, keywords, env)
        ),
        _ => false,
    }
}

fn dep_reaches_dict(start: &str, dname: &str, deps: &ModuleDeps) -> bool
{
    reachable_deps(start, deps, &|k| deps.fn_dict_mutators.contains(k) || (!dname.is_empty() && k == dname))
}

pub(super) fn call_may_mutate_dict_env(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], dname: &str, env: &EffectEnv<'_>) -> bool
{
    if is_key_preserving_env(func, args, keywords, env) { return false; }
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if matches!(attr.as_str(), "pop" | "clear" | "popitem") { if let Some(vt) = env.expr_types.get(&value.id) { if matches!(resolve_type(vt, env.type_env), TType::Dict(_, _) | TType::TypedDict(_)) { return dict_var_may_alias(vt, value, dname, env); } } }
        return true;
    }
    let ExprKind::Name(fn_n) = &func.kind else { return true; };
    if env.in_func && env.scopes.lookup_since(env.scope, env.fn_scope, fn_n).is_some() { return true; }
    if env.module_deps.fn_deps.contains_key(fn_n)
    {
        if args.iter().chain(keywords.iter().map(|(_, v)| v)).any(|a| expr_exposes_name(a, dname)) { return true; }
        return dep_reaches_dict(fn_n, dname, env.module_deps);
    }
    if let Some(TType::Type(inner)) = env.scopes.lookup(env.scope, fn_n).map(|s| resolve_type(&s.ty, env.type_env))
    {
        if let TType::Class(cls) = resolve_type(&inner, env.type_env)
        {
            for h in ["__init__", "__post_init__"] { if let Some(k) = find_dep_key(&format!("{}.{h}", cls.name), env.module_deps) { if dep_reaches_dict(&k, dname, env.module_deps) { return true; } } }
            return !is_top_local_cls(&cls.name, env);
        }
    }
    true
}

fn handle_sym_ref(n: &str, has_cls_gl: bool, gl: &mut Vec<String>, all: &mut bool, env: &EffectEnv<'_>)
{
    let is_local = env.in_func && env.scopes.lookup_since(env.scope, env.fn_scope, n).is_some();
    if !is_local && env.module_deps.fn_deps.contains_key(n) { gl.push(n.to_string()); return; }
    let Some(s) = env.scopes.lookup(env.scope, n) else { return; };
    if let TType::Type(inner) = resolve_type(&s.ty, env.type_env)
    {
        if let TType::Class(cls) = resolve_type(&inner, env.type_env)
        {
            if is_local || !is_top_local_cls(&cls.name, env) { *all = true; }
            else { for h in ["__init__", "__post_init__"] { if let Some(k) = find_dep_key(&format!("{}.{h}", cls.name), env.module_deps) { gl.push(k); } } }
            return;
        }
    }
    if type_may_hold_callable(&s.ty, has_cls_gl, env.type_env, &mut HashSet::new()) { *all = true; }
}

pub(super) fn apply_nl_inval(entries: &[String], gl: &mut Vec<String>, all: &mut bool, has_cls_gl: bool, facts: &mut NarrowFacts, env: &EffectEnv<'_>, aliases: &HashMap<String, String>) -> Vec<String>
{
    let (mut writes, cf) = (HashMap::<String, WriteValKind>::new(), env.closure_flow);
    if !*all
    {
        let (mut vis, mut q) = (HashSet::new(), entries.iter().cloned().collect::<VecDeque<_>>());
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            for m in cf.nonlocal_writers.get(&cur).into_iter().chain(cf.local_class_writers.get(&cur)) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(cs) = cf.nested_calls.get(&cur)
            {
                for c in cs
                {
                    let r = resolve_alias(aliases, c);
                    if c.starts_with('.') { for k in cf.local_class_writers.keys().chain(cf.nested_calls.keys()) { if k.ends_with(c) { q.push_back(k.clone()); } } for k in env.module_deps.fn_global_writes.keys() { if k.ends_with(c) { gl.push(k.clone()); } } }
                    else if cf.local_classes.contains(c) { q.push_back(format!("{c}.__init__")); q.push_back(format!("{c}.__post_init__")); }
                    else if cf.knows_nested(r) { q.push_back(r.to_string()); }
                    else { handle_sym_ref(c, has_cls_gl, gl, all, env); }
                }
            }
            if *all { break; }
        }
    }
    if *all { for m in cf.nonlocal_writers.values().chain(cf.local_class_writers.values()) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    apply_writes(writes, facts, env.type_env)
}

pub(super) fn apply_gl_inval(entries: &[String], mut all: bool, facts: &mut NarrowFacts, env: &EffectEnv<'_>) -> Vec<String>
{
    if env.module_deps.global_mutated.is_empty() { return Vec::new(); }
    let mut writes: HashMap<String, WriteValKind> = HashMap::new();
    if !all
    {
        let (mut vis, mut q) = (HashSet::new(), entries.iter().filter_map(|e| find_dep_key(e, env.module_deps)).collect::<VecDeque<_>>());
        while let Some(cur) = q.pop_front()
        {
            if !vis.insert(cur.clone()) { continue; }
            if env.module_deps.fn_opaque_callers.contains(&cur) { all = true; break; }
            if let Some(m) = env.module_deps.fn_global_writes.get(&cur) { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } }
            if let Some(ds) = env.module_deps.fn_deps.get(&cur) { for d in ds { if let Some(k) = find_dep_key(d, env.module_deps) { q.push_back(k); } for h in ["__init__", "__post_init__"] { if let Some(hk) = find_dep_key(&format!("{d}.{h}"), env.module_deps) { q.push_back(hk); } } } }
        }
    }
    if all { for m in env.module_deps.fn_global_writes.values() { for (k, v) in m { merge_write_kind(&mut writes, k.clone(), *v); } } }
    apply_writes(writes, facts, env.type_env)
}

pub(super) fn invalidate_call_vars(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], facts: &mut NarrowFacts, aliases: &HashMap<String, String>, env: &EffectEnv<'_>) -> Vec<String>
{
    let has_cls_gl = env.module_deps.fn_global_writes.keys().any(|k| k.contains('.'));
    let (mut nl, mut gl, mut all) = (Vec::new(), Vec::new(), false);
    if let ExprKind::Name(n) = &func.kind
    {
        let r = resolve_alias(aliases, n);
        if env.closure_flow.knows_nested(r) { nl.push(r.to_string()); }
        else if env.scopes.lookup(env.scope, n).is_some() { handle_sym_ref(n, has_cls_gl, &mut gl, &mut all, env); }
        else if !is_key_preserving_env(func, args, keywords, env) { all = true; }
    }
    else if !is_key_preserving_env(func, args, keywords, env) { all = true; }
    for e in args.iter().chain(keywords.iter().map(|(_, v)| v))
    {
        let is_cb = env.expr_types.get(&e.id).is_some_and(|t| matches!(resolve_type(t, env.type_env), TType::Func(_) | TType::Unknown));
        if let ExprKind::Name(n) = &e.kind
        {
            let r = resolve_alias(aliases, n);
            if env.closure_flow.knows_nested(r) { nl.push(r.to_string()); }
            else if env.module_deps.fn_deps.contains_key(n) && (!env.in_func || env.scopes.lookup_since(env.scope, env.fn_scope, n).is_none()) { gl.push(n.clone()); }
            else if is_cb { all = true; }
        }
        else if matches!(&e.kind, ExprKind::Lambda { .. }) || is_cb { all = true; }
    }
    let mut dropped = apply_nl_inval(&nl, &mut gl, &mut all, has_cls_gl, facts, env, aliases);
    dropped.extend(apply_gl_inval(&gl, all, facts, env));
    dropped
}
