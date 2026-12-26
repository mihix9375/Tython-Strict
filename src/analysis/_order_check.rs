//! Module-level definition order and transitive call-order dependency tracking (`#77`, `#103`, `#135`, `#145`, `#159`, `#187`, `#188`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_closure_flow::WriteValKind;
use crate::analysis::_init_methods::collect_class_method_reads;
use crate::analysis::_dict_mutators::collect_fn_dict_mutators;
use crate::analysis::_order_extra::collect_global_writes;
use crate::analysis::_order_refs::{build_param_classes, collect_block_refs, RefEnv};
use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, Stmt, StmtKind};
use crate::syntax::token::Span;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Tracks top-level names, transitive call deps, class bases, globals, and `__init__` method reads.
#[derive(Debug, Default, Clone)]
pub struct ModuleDeps
{
    pub top_names: HashSet<String>,
    pub fn_deps: HashMap<String, Vec<String>>,
    pub class_bases: HashMap<String, Vec<String>>,
    pub global_mutated: HashSet<String>,
    pub(crate) fn_global_writes: HashMap<String, HashMap<String, WriteValKind>>,
    pub(crate) fn_dict_mutators: HashSet<String>,
    pub method_self_reads: HashMap<String, HashSet<String>>,
    pub method_self_calls: HashMap<String, HashSet<String>>,
}

fn scan_top_names(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::FuncDef { name, .. } | StmtKind::ClassDef { name, .. }
            | StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. }
            | StmtKind::VarDecl { name, .. } => { out.insert(name.clone()); }
            StmtKind::Import { names } => for (n, a) in names
            {
                if n != "*" { out.insert(a.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n)).to_string()); }
            },
            StmtKind::ImportFrom { names, .. } => for (n, a) in names
            {
                if n != "*" { out.insert(a.as_deref().unwrap_or(n.as_str()).to_string()); }
            },
            StmtKind::If { body, orelse, .. } => { scan_top_names(body, out); scan_top_names(orelse, out); }
            _ => {}
        }
    }
}

impl ModuleDeps
{
    /// Scan top-level statements and class methods in `module`.
    pub fn from_module(module: &ModuleNode) -> Self
    {
        let mut out = Self::default();
        scan_top_names(&module.body, &mut out.top_names);
        for stmt in &module.body
        {
            if let StmtKind::ClassDef { name: cls, bases, .. } = &stmt.kind
            {
                let bs: Vec<String> = bases.iter().filter_map(|b| match &b.kind { ExprKind::Name(n) if n != "object" && n != "Generic" => Some(n.clone()), _ => None }).collect();
                out.class_bases.insert(cls.clone(), bs);
            }
        }
        for stmt in &module.body
        {
            match &stmt.kind
            {
                StmtKind::FuncDef { name, params, body, .. } =>
                {
                    let mut locals = collect_fn_local_decls(body);
                    locals.extend(params.iter().map(|p| p.name.clone()));
                    let env = RefEnv { top: &out.top_names, cls_ctx: None, class_bases: &out.class_bases, param_classes: build_param_classes(params) };
                    let mut refs = HashSet::new();
                    collect_block_refs(body, &locals, &env, &mut refs);
                    refs.remove(name);
                    out.fn_deps.insert(name.clone(), refs.into_iter().collect());
                }
                StmtKind::ClassDef { name: cls, methods, .. } =>
                {
                    for m in methods
                    {
                        if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind
                        {
                            let mut locals = collect_fn_local_decls(body);
                            locals.extend(params.iter().map(|p| p.name.clone()));
                            let env = RefEnv { top: &out.top_names, cls_ctx: Some(cls.as_str()), class_bases: &out.class_bases, param_classes: build_param_classes(params) };
                            let mut refs = HashSet::new();
                            collect_block_refs(body, &locals, &env, &mut refs);
                            let key = format!("{cls}.{mn}");
                            refs.remove(&key);
                            out.fn_deps.insert(key, refs.into_iter().collect());
                        }
                    }
                }
                _ => {}
            }
        }
        let (gm, fgw) = collect_global_writes(module);
        out.global_mutated = gm;
        out.fn_global_writes = fgw;
        out.fn_dict_mutators = collect_fn_dict_mutators(module, &out.fn_deps);
        let (mr, mc) = collect_class_method_reads(module);
        out.method_self_reads = mr;
        out.method_self_calls = mc;
        out
    }
}

fn find_dep_key(raw: &str, deps: &ModuleDeps) -> Option<String>
{
    if deps.fn_deps.contains_key(raw) { return Some(raw.to_string()); }
    let (cls, member) = raw.split_once('.')?;
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([cls.to_string()]);
    while let Some(cur) = queue.pop_front()
    {
        if !visited.insert(cur.clone()) { continue; }
        let k = format!("{cur}.{member}");
        if deps.fn_deps.contains_key(&k) { return Some(k); }
        if let Some(bases) = deps.class_bases.get(&cur) { for b in bases { queue.push_back(b.clone()); } }
    }
    None
}

fn resolve_entry(func: &Expr, callee_t: &TType, ctx: &CheckContext) -> Option<String>
{
    match &func.kind
    {
        ExprKind::Name(n) =>
        {
            if ctx.module_deps.fn_deps.contains_key(n) { return Some(n.clone()); }
            if let TType::Type(inner) = resolve_type(callee_t, &ctx.type_env)
            {
                if let TType::Class(c) = resolve_type(&inner, &ctx.type_env)
                {
                    return find_dep_key(&format!("{}.__init__", c.name), &ctx.module_deps);
                }
            }
            None
        }
        ExprKind::Attribute { value, attr } =>
        {
            let rt = ctx.expr_types.get(&value.id)?;
            let cls = match resolve_type(rt, &ctx.type_env)
            {
                TType::Class(c) => c,
                TType::Type(inner) => match resolve_type(&inner, &ctx.type_env) { TType::Class(c) => c, _ => return None },
                _ => return None,
            };
            find_dep_key(&format!("{}.{attr}", cls.name), &ctx.module_deps)
        }
        _ => None,
    }
}

/// Check top-level call/member entry point against `ctx.runtime_defined` (`#77`, `#135`, `#145`, `#187`, `#188`).
pub(crate) fn check_entry_order(entry: &str, span: Span, ctx: &mut CheckContext)
{
    let Some(start) = find_dep_key(entry, &ctx.module_deps) else { return; };
        let (mut visited, mut queue) = (HashSet::from([start.clone()]), VecDeque::from([start.clone()]));
        while let Some(cur) = queue.pop_front()
        {
            let Some(deps) = ctx.module_deps.fn_deps.get(&cur) else { continue; };
            for dep in deps
            {
                let needed = dep.split('.').next().unwrap_or(dep.as_str());
                if !ctx.runtime_defined.contains(needed) { ctx.span_error(span, "TY202", format!("Function '{start}' uses '{needed}' before its definition")); return; }
                if let Some(next_k) = find_dep_key(dep, &ctx.module_deps) { if visited.insert(next_k.clone()) { queue.push_back(next_k); } }
            }
        }
}

/// Check top-level `@property` or dunder access order (`#188`).
pub(crate) fn check_member_order(ty: &TType, member: &str, span: Span, ctx: &mut CheckContext)
{
    if ctx.in_func || !ctx.checking_top_level { return; }
    if let TType::Class(c) = resolve_type(ty, &ctx.type_env)
    {
        check_entry_order(&format!("{}.{member}", c.name), span, ctx);
    }
}

/// Check at top-level call time whether calling `func` or its callback args hits a not-yet-defined name (`#234`).
pub(crate) fn check_call_order(func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], callee_t: &TType, span: Span, ctx: &mut CheckContext)
{
    if let Some(entry) = resolve_entry(func, callee_t, ctx) { check_entry_order(&entry, span, ctx); }
    for e in args.iter().chain(keywords.iter().map(|(_, v)| v))
    {
        if let ExprKind::Name(n) = &e.kind { if ctx.module_deps.fn_deps.contains_key(n) { check_entry_order(n, e.span, ctx); } }
        else if let ExprKind::Attribute { value, attr } = &e.kind { if let Some(rt) = ctx.expr_types.get(&value.id) { if let TType::Class(c) = resolve_type(rt, &ctx.type_env) { check_entry_order(&format!("{}.{attr}", c.name), e.span, ctx); } else if let TType::Type(i) = resolve_type(rt, &ctx.type_env) { if let TType::Class(c) = resolve_type(&i, &ctx.type_env) { check_entry_order(&format!("{}.{attr}", c.name), e.span, ctx); } } } }
    }
}
