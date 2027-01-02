//! Unified invalidation engine using disjoint `EffectEnv` borrowing (ZERO `std::mem::take`).

use std::collections::HashMap;

use crate::analysis::dep_order::{find_dep_key, ModuleDeps};
use crate::analysis::dep_order::global_writes::is_fully_local_class;
use crate::analysis::check_ctx::{CheckContext, LoopFrame};
use crate::analysis::effects::call_inval::{
    apply_gl_inval, apply_nl_inval, call_may_mutate_dict_env, invalidate_call_vars,
};
use crate::analysis::effects::hooks::check_closure_unbound_reads;
use crate::analysis::effects::summary::{reachable_deps, ClosureFlow, WriteValKind};
use crate::analysis::effects::type_walk::visit_nested_nominal;
use crate::analysis::flow::{FlowState, NarrowFacts};
use crate::analysis::scope::{ScopeId, ScopeTable};
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{Expr, NodeId};
use crate::syntax::token::Span;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::TType;

/// Read-only view of `CheckContext` enabling disjoint `&mut FlowState` borrowing without `mem::take`.
#[derive(Clone, Copy)]
pub(crate) struct EffectEnv<'a>
{
    pub filename: &'a str, pub scopes: &'a ScopeTable, pub scope: ScopeId, pub fn_scope: ScopeId, pub in_func: bool,
    pub type_env: &'a TypeEnv, pub expr_types: &'a HashMap<NodeId, TType>,
    pub module_deps: &'a ModuleDeps, pub closure_flow: &'a ClosureFlow,
    pub facts_for_lookup: Option<&'a NarrowFacts>,
}

impl<'a> EffectEnv<'a>
{
    pub fn from_ctx(ctx: &'a CheckContext) -> Self
    { Self { filename: &ctx.filename, scopes: &ctx.scopes, scope: ctx.scope, fn_scope: ctx.fn_scope, in_func: ctx.in_func, type_env: &ctx.type_env, expr_types: &ctx.expr_types, module_deps: &ctx.module_deps, closure_flow: &ctx.closure_flow, facts_for_lookup: Some(&ctx.flow.facts) } }

    pub fn lookup_var(&self, name: &str) -> Option<TType>
    {
        self.facts_for_lookup.and_then(|f| f.var_type(name).cloned())
            .or_else(|| self.scopes.lookup(self.scope, name).map(|s| s.ty.clone()))
    }
}

pub(super) fn split_ctx(ctx: &mut CheckContext) -> (EffectEnv<'_>, &mut FlowState, &mut Vec<LoopFrame>)
{
    let env = EffectEnv { filename: &ctx.filename, scopes: &ctx.scopes, scope: ctx.scope, fn_scope: ctx.fn_scope, in_func: ctx.in_func, type_env: &ctx.type_env, expr_types: &ctx.expr_types, module_deps: &ctx.module_deps, closure_flow: &ctx.closure_flow, facts_for_lookup: None };
    (env, &mut ctx.flow, &mut ctx.loop_frames)
}

pub(super) fn record_writes(frames: &mut [LoopFrame], dropped: Vec<String>)
{
    for v in dropped { for f in frames.iter_mut() { f.written.insert(v.clone()); } }
}

pub(super) fn apply_writes(writes: HashMap<String, WriteValKind>, facts: &mut NarrowFacts, env: &TypeEnv) -> Vec<String>
{
    writes.into_iter().filter_map(|(v, wk)| facts.apply_outer_write(&v, wk, env).then_some(v)).collect()
}

/// Transitive check: can `start` reach dict mutations, global writes, or opaque calls?
pub(super) fn dep_may_mutate_any(start: &str, deps: &ModuleDeps) -> bool
{
    reachable_deps(start, deps, &|k|
        deps.fn_dict_mutators.contains(k) || deps.fn_global_writes.contains_key(k) || deps.fn_opaque_callers.contains(k)
    )
}

/// Apply post-call dict-key and `nonlocal`/global invalidation directly onto `ctx.flow`.
pub(crate) fn invalidate_call(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], span: Span, ctx: &mut CheckContext)
{
    check_closure_unbound_reads(func, args, keywords, span, ctx);
    let (env, flow, frames) = split_ctx(ctx);
    let dnames = flow.facts.dict_names();
    for d in dnames { if call_may_mutate_dict_env(func, args, keywords, &d, &env) { flow.facts.remove_dict(&d); } }
    let dropped = invalidate_call_vars(func, args, keywords, &mut flow.facts, &flow.fn_aliases, &env);
    record_writes(frames, dropped);
}

/// Conservatively invalidate all dict keys, `excluded_int`, and incompatible `nonlocal`/global vars.
pub(crate) fn invalidate_all_nl_gl(ctx: &mut CheckContext)
{
    let (env, flow, frames) = split_ctx(ctx);
    flow.facts.clear_dict_keys();
    flow.facts.clear_excluded_int();
    let mut dropped = apply_nl_inval(&[], &mut Vec::new(), &mut true, true, &mut flow.facts, &env, &flow.fn_aliases);
    dropped.extend(apply_gl_inval(&[], true, &mut flow.facts, &env));
    record_writes(frames, dropped);
}

fn is_cur_mod_cls(c: &crate::types::typesys::ClassType, filename: &str) -> bool
{
    let canon = crate::analysis::module_loader::real_file_path(Some(filename)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| filename.to_string());
    c.def_id == c.name || c.def_id.starts_with(&format!("{canon}#"))
}

fn inval_all_nl_gl_facts(facts: &mut NarrowFacts, env: &EffectEnv<'_>) -> Vec<String>
{
    facts.clear_dict_keys(); facts.clear_excluded_int();
    let mut dropped = apply_nl_inval(&[], &mut Vec::new(), &mut true, true, facts, env, &HashMap::new());
    dropped.extend(apply_gl_inval(&[], true, facts, env));
    dropped
}

/// Invalidate `facts` for accessing a `@property` or dunder member (local-class `nonlocal` & globals).
pub(crate) fn invalidate_member_on_facts(recv_t: &TType, attr: &str, facts: &mut NarrowFacts, env: &EffectEnv<'_>) -> Vec<String>
{
    let mut dropped = Vec::new();
    visit_nested_nominal(recv_t, env.type_env, 0, &mut |nom|
    {
        match nom
        {
            TType::Class(c) =>
            {
                let key = format!("{}.{attr}", c.name);
                let mut dropped_now = false;
                if env.closure_flow.local_classes.contains(&c.name) && is_cur_mod_cls(c, env.filename)
                {
                    let mut entries = vec![key.clone()];
                    let (mut q, mut seen) = (std::collections::VecDeque::from([c.name.clone()]), std::collections::HashSet::new());
                    while let Some(cn) = q.pop_front() { if seen.insert(cn.clone()) { if let Some(bns) = env.closure_flow.local_class_bases.get(&cn) { for bn in bns { entries.push(format!("{bn}.{attr}")); q.push_back(bn.clone()); } } } }
                    let (mut gl, mut all) = (Vec::new(), false);
                    dropped.extend(apply_nl_inval(&entries, &mut gl, &mut all, env.module_deps.fn_global_writes.keys().any(|k| k.contains('.')), facts, env, &HashMap::new()));
                    dropped.extend(apply_gl_inval(&gl, all, facts, env));
                    dropped_now = all || !gl.is_empty() || entries.iter().any(|e| env.closure_flow.local_class_writers.contains_key(e));
                }
                if dropped_now { facts.clear_dict_keys(); facts.clear_excluded_int(); }
                else if !(env.closure_flow.local_classes.contains(&c.name) && is_cur_mod_cls(c, env.filename)) && is_cur_mod_cls(c, env.filename)
                {
                    match find_dep_key(&key, env.module_deps)
                    {
                        Some(k) => { facts.retain_dicts(|d| !reachable_deps(&k, env.module_deps, &|x| env.module_deps.fn_dict_mutators.contains(x) || x == d)); if dep_may_mutate_any(&k, env.module_deps) { facts.clear_excluded_int(); } dropped.extend(apply_gl_inval(&[k], false, facts, env)); }
                        None if is_fully_local_class(&c.name, env.module_deps) => {}
                        None => dropped.extend(inval_all_nl_gl_facts(facts, env)),
                    }
                }
                else { dropped.extend(inval_all_nl_gl_facts(facts, env)); }
            }
            TType::Interface(_) => dropped.extend(inval_all_nl_gl_facts(facts, env)),
            _ => {}
        }
        false
    });
    dropped
}

/// Apply property/dunder invalidation directly onto `ctx.flow.facts`.
pub(crate) fn invalidate_member(recv_t: &TType, attr: &str, ctx: &mut CheckContext)
{
    let (env, flow, frames) = split_ctx(ctx);
    let dropped = invalidate_member_on_facts(recv_t, attr, &mut flow.facts, &env);
    record_writes(frames, dropped);
}

pub(super) fn invalidate_dunders_inner(ty: &TType, dunders: &[&str], nested: bool, facts: &mut NarrowFacts, env: &EffectEnv<'_>) -> Vec<String>
{
    let mut dropped = Vec::new();
    let mut hit = |nom: &TType|
    {
        match nom
        {
            TType::Class(_) => { let b = collect_class_bundle(nom, env.type_env); for d in dunders { if b.methods.contains_key(*d) { dropped.extend(invalidate_member_on_facts(nom, d, facts, env)); } } }
            TType::Interface(_) => dropped.extend(invalidate_member_on_facts(nom, dunders.first().copied().unwrap_or("__call__"), facts, env)),
            _ => {}
        }
        false
    };
    if nested { visit_nested_nominal(ty, env.type_env, 0, &mut hit); }
    else { match resolve_type(ty, env.type_env) { TType::Union(ms) => for m in ms { hit(&resolve_type(&m, env.type_env)); }, other => { hit(&other); } } }
    dropped
}

pub(crate) fn invalidate_dunders(ty: &TType, dunders: &[&str], ctx: &mut CheckContext)
{
    let (env, flow, frames) = split_ctx(ctx);
    let dropped = invalidate_dunders_inner(ty, dunders, false, &mut flow.facts, &env);
    record_writes(frames, dropped);
}

pub(crate) fn invalidate_nested_dunders(ty: &TType, dunders: &[&str], ctx: &mut CheckContext)
{
    let (env, flow, frames) = split_ctx(ctx);
    let dropped = invalidate_dunders_inner(ty, dunders, true, &mut flow.facts, &env);
    record_writes(frames, dropped);
}

pub(crate) fn invalidate_fstring_interp(ty: &TType, ctx: &mut CheckContext)
{
    invalidate_nested_dunders(ty, &["__format__", "__str__", "__repr__"], ctx);
}
