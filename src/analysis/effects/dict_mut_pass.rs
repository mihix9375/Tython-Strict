//! Two-pass module summary collecting functions/methods that may mutate dict keys or make opaque calls.

use std::collections::HashSet;

use crate::analysis::dep_order::ModuleDeps;
use crate::analysis::scope::checks::collect_fn_local_decls;
use crate::analysis::dep_order::global_writes::is_fully_local_class;
use crate::analysis::ast_walk::{for_each_expr_child, for_each_stmt_block, for_each_stmt_expr, target_has_subscript};
use crate::analysis::builtins::BUILTIN_DECORATORS;
use crate::analysis::effects::catalog::{
    builtin_effect, visit_expr_implicit_dunders, visit_stmt_implicit_dunders, CallEffect, ALL_DUNDERS,
};
use crate::analysis::effects::summary::reachable_deps;
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, ParamNode, Stmt, StmtKind, TypeNode};

const PURE_STDLIB: &[&str] = &[
    "typing", "typing_extensions", "dataclasses", "collections.abc", "math", "re", "json",
    "datetime", "pathlib", "functools", "sys", "os", "__future__",
];

/// Collect functions/methods that may mutate dict keys or make opaque calls (including indirect dunder calls).
pub(crate) fn collect_fn_dict_mutators(module: &ModuleNode, deps: &ModuleDeps) -> (HashSet<String>, HashSet<String>)
{
    let cm: HashSet<String> = deps.fn_deps.keys().filter_map(|k| k.split_once('.').map(|(_, m)| m.to_string())).collect();
    let (mut dm, mut oc, empty) = (HashSet::new(), HashSet::new(), HashSet::new());
    scan_mut_pass(&module.body, deps, &cm, &empty, &empty, &mut dm, &mut oc);
    let (mut dm_ds, mut oc_ds) = (HashSet::new(), HashSet::new());
    if has_ext_types(&module.body)
    {
        for d in ALL_DUNDERS { dm_ds.insert((*d).to_string()); oc_ds.insert((*d).to_string()); }
    }
    else
    {
        for k in deps.fn_deps.keys()
        {
            if let Some((_, d)) = k.split_once('.')
            {
                if ALL_DUNDERS.contains(&d)
                {
                    if reachable_deps(k, deps, &|n| dm.contains(n)) { dm_ds.insert(d.to_string()); }
                    if reachable_deps(k, deps, &|n| oc.contains(n) || deps.fn_global_writes.contains_key(n)) { oc_ds.insert(d.to_string()); }
                }
            }
        }
    }
    if !dm_ds.is_empty() || !oc_ds.is_empty() { scan_mut_pass(&module.body, deps, &cm, &dm_ds, &oc_ds, &mut dm, &mut oc); }
    (dm, oc)
}

fn has_ext_types(stmts: &[Stmt]) -> bool
{
    stmts.iter().any(|s| match &s.kind
    {
        StmtKind::InterfaceDef { .. } => true,
        StmtKind::Import { names } => names.iter().any(|(m, _)| !PURE_STDLIB.contains(&m.as_str())),
        StmtKind::ImportFrom { module, level, .. } => *level > 0 || !PURE_STDLIB.contains(&module.as_str()),
        _ => { let mut hit = false; for_each_stmt_block(s, false, &mut |blk| if has_ext_types(blk) { hit = true; }); hit }
    })
}

fn scan_mut_pass(stmts: &[Stmt], deps: &ModuleDeps, cm: &HashSet<String>, dm_ds: &HashSet<String>, oc_ds: &HashSet<String>, dm: &mut HashSet<String>, oc: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } => scan_fn_mut(name, params, body, deps, cm, dm_ds, oc_ds, dm, oc),
            StmtKind::ClassDef { name: cls, methods, .. } =>
                for m in methods { if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind { scan_fn_mut(&format!("{cls}.{mn}"), params, body, deps, cm, dm_ds, oc_ds, dm, oc); } },
            _ => for_each_stmt_block(s, false, &mut |blk| scan_mut_pass(blk, deps, cm, dm_ds, oc_ds, dm, oc)),
        }
    }
}

fn is_safe_type_node(t: &TypeNode, deps: &ModuleDeps) -> bool
{
    match t
    {
        TypeNode::Named { name, .. } => matches!(name.as_str(), "int" | "float" | "str" | "bytes" | "bool" | "None" | "list" | "dict" | "set" | "tuple" | "range") || is_fully_local_class(name, deps),
        TypeNode::Literal { .. } | TypeNode::EmptyTuple { .. } | TypeNode::DictShape { .. } => true,
        TypeNode::Union { members, .. } => members.iter().all(|x| is_safe_type_node(x, deps)),
        _ => false,
    }
}

fn is_safe_operand(e: &Expr, safe_locals: &HashSet<String>) -> bool
{
    matches!(&e.kind, ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::RawPyStr(_) | ExprKind::Bytes(_) | ExprKind::NoneLit | ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Set(_) | ExprKind::Tuple(_))
        || matches!(&e.kind, ExprKind::Name(n) if safe_locals.contains(n))
}

fn collect_safe_locals(params: &[ParamNode], body: &[Stmt], deps: &ModuleDeps) -> HashSet<String>
{
    let mut out = HashSet::new();
    for p in params { if p.type_ann.as_ref().is_some_and(|t| is_safe_type_node(t, deps)) { out.insert(p.name.clone()); } }
    for s in body { if let StmtKind::VarDecl { name, type_ann, value, .. } = &s.kind { if type_ann.as_ref().is_some_and(|t| is_safe_type_node(t, deps)) || (type_ann.is_none() && value.as_ref().is_some_and(|v| is_safe_operand(v, &out))) { out.insert(name.clone()); } } }
    out
}

fn scan_fn_mut(key: &str, params: &[ParamNode], body: &[Stmt], deps: &ModuleDeps, cm: &HashSet<String>, dm_ds: &HashSet<String>, oc_ds: &HashSet<String>, dm: &mut HashSet<String>, oc: &mut HashSet<String>)
{
    let mut locals = collect_fn_local_decls(body);
    locals.extend(params.iter().map(|p| p.name.clone()));
    let sl = if dm_ds.is_empty() && oc_ds.is_empty() { HashSet::new() } else { collect_safe_locals(params, body, deps) };
    if stmts_may_mut(body, &locals, &sl, deps, cm, true, dm_ds) { dm.insert(key.to_string()); }
    if stmts_may_mut(body, &locals, &sl, deps, cm, false, oc_ds) { oc.insert(key.to_string()); }
}

fn stmts_may_mut(stmts: &[Stmt], locals: &HashSet<String>, sl: &HashSet<String>, deps: &ModuleDeps, cm: &HashSet<String>, check_dict: bool, ds: &HashSet<String>) -> bool
{
    stmts.iter().any(|s|
    {
        if matches!(&s.kind, StmtKind::Del { targets } if check_dict && targets.iter().any(target_has_subscript)) { return true; }
        if !ds.is_empty() && visit_stmt_implicit_dunders(s, &mut |sub, dlist, _| !is_safe_operand(sub, sl) && dlist.iter().any(|d| ds.contains(*d))) { return true; }
        if let StmtKind::FuncDef { decorators, .. } | StmtKind::ClassDef { decorators, .. } = &s.kind
        {
            if decorators.iter().any(|d| matches!(&d.kind, ExprKind::Name(n) if !BUILTIN_DECORATORS.contains(&n.as_str()) && !deps.fn_deps.contains_key(n))) { return true; }
        }
        if let StmtKind::ClassDef { methods, body, .. } = &s.kind
        {
            for m in methods
            {
                if let StmtKind::FuncDef { params, body: mb, .. } = &m.kind
                {
                    let mut ml = collect_fn_local_decls(mb); ml.extend(params.iter().map(|p| p.name.clone()));
                    let msl = if ds.is_empty() { HashSet::new() } else { collect_safe_locals(params, mb, deps) };
                    if stmts_may_mut(mb, &ml, &msl, deps, cm, check_dict, ds) { return true; }
                }
            }
            for bs in body { if !matches!(&bs.kind, StmtKind::FuncDef { .. }) && stmts_may_mut(std::slice::from_ref(bs), locals, sl, deps, cm, check_dict, ds) { return true; } }
        }
        let mut bad = false;
        for_each_stmt_expr(s, &mut |e| if expr_may_mut(e, locals, sl, deps, cm, check_dict, ds) { bad = true; });
        if bad { return true; }
        for_each_stmt_block(s, false, &mut |blk| if stmts_may_mut(blk, locals, sl, deps, cm, check_dict, ds) { bad = true; });
        bad
    })
}

fn expr_may_mut(root: &Expr, locals: &HashSet<String>, sl: &HashSet<String>, deps: &ModuleDeps, cm: &HashSet<String>, check_dict: bool, ds: &HashSet<String>) -> bool
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        if let ExprKind::Call { func, .. } = &cur.kind
        {
            let safe = match &func.kind
            {
                ExprKind::Name(n) => !locals.contains(n) && (deps.fn_deps.contains_key(n) || !matches!(builtin_effect(n), CallEffect::Opaque)),
                ExprKind::Attribute { attr, .. } => !cm.contains(attr.as_str()) && (
                    (!check_dict && matches!(attr.as_str(), "pop" | "clear" | "popitem"))
                        || matches!(attr.as_str(), "startswith" | "endswith" | "strip" | "lstrip" | "rstrip"
                            | "lower" | "upper" | "split" | "rsplit" | "splitlines" | "join" | "replace"
                            | "find" | "rfind" | "isdigit" | "isalpha" | "isalnum" | "isspace"
                            | "islower" | "isupper" | "encode" | "decode")
                ),
                _ => false,
            };
            if !safe { return true; }
        }
        if !ds.is_empty() && visit_expr_implicit_dunders(cur, &|n| locals.contains(n), &mut |sub, dlist, _| !is_safe_operand(sub, sl) && dlist.iter().any(|d| ds.contains(*d))) { return true; }
        for_each_expr_child(cur, false, &mut |c| stack.push(c));
    }
    false
}
