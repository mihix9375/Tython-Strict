//! Global-write tracking, call-site invalidation, nested nonlocal scan, and static non-empty check (`#192`, `#193`, `#213`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_ctrl_hoist::collect_nonlocal_writes;
use crate::analysis::_order_check::ModuleDeps;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, Stmt, StmtKind};

/// Collect module-level `let` variables written in top-level functions and class methods (`#193`).
pub(super) fn collect_global_writes(
    module: &ModuleNode,
) -> (HashSet<String>, HashMap<String, HashSet<String>>)
{
    let top_lets: HashSet<String> = module.body.iter().filter_map(|s| match &s.kind
    {
        StmtKind::VarDecl { kind: crate::syntax::ast::VarKind::Let, name, .. } => Some(name.clone()),
        _ => None,
    }).collect();
    let (mut all, mut by_fn) = (HashSet::new(), HashMap::new());
    for s in &module.body
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let ws = collect_fn_globals(params, body, &top_lets);
                if !ws.is_empty() { all.extend(ws.iter().cloned()); by_fn.insert(name.clone(), ws); }
            }
            StmtKind::ClassDef { name: cls, methods, .. } =>
            {
                for m in methods
                {
                    if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind
                    {
                        let ws = collect_fn_globals(params, body, &top_lets);
                        if !ws.is_empty() { all.extend(ws.iter().cloned()); by_fn.insert(format!("{cls}.{mn}"), ws); }
                    }
                }
            }
            _ => {}
        }
    }
    (all, by_fn)
}

fn collect_fn_globals(params: &[crate::syntax::ast::ParamNode], stmts: &[Stmt], top_lets: &HashSet<String>) -> HashSet<String>
{
    let mut decls = HashSet::new();
    let mut shadowed: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
    scan_global_decls(stmts, &mut decls, &mut shadowed);
    for t in top_lets { if !shadowed.contains(t) { decls.insert(t.clone()); } }
    if decls.is_empty() { return HashSet::new(); }
    let mut writes = HashSet::new();
    scan_writes(stmts, &decls, &mut writes);
    writes
}

fn scan_global_decls(stmts: &[Stmt], out: &mut HashSet<String>, shadowed: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Global(ns) => out.extend(ns.iter().cloned()),
            StmtKind::VarDecl { name, .. } => { shadowed.insert(name.clone()); }
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                { scan_global_decls(body, out, shadowed); scan_global_decls(orelse, out, shadowed); }
            StmtKind::With { body, .. } => scan_global_decls(body, out, shadowed),
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_global_decls(body, out, shadowed); scan_global_decls(orelse, out, shadowed); scan_global_decls(finalbody, out, shadowed); for h in handlers { scan_global_decls(&h.body, out, shadowed); } }
            StmtKind::Match { cases, .. } => for c in cases { scan_global_decls(&c.body, out, shadowed); },
            _ => {}
        }
    }
}

fn mark_target(t: &Expr, decls: &HashSet<String>, out: &mut HashSet<String>)
{
    match &t.kind
    {
        ExprKind::Name(n) if decls.contains(n) => { out.insert(n.clone()); }
        ExprKind::Tuple(es) | ExprKind::List(es) => for e in es { mark_target(e, decls, out); },
        ExprKind::Starred(i) => mark_target(i, decls, out),
        _ => {}
    }
}

fn scan_writes(stmts: &[Stmt], decls: &HashSet<String>, out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, .. } => mark_target(target, decls, out),
            StmtKind::AssignChain { targets, .. } => for t in targets { mark_target(t, decls, out); },
            StmtKind::Del { targets } => for t in targets { mark_target(t, decls, out); },
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } =>
                { scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::For { target, body, orelse, .. } =>
                { mark_target(target, decls, out); scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::With { body, .. } => scan_writes(body, decls, out),
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_writes(body, decls, out); scan_writes(orelse, decls, out); scan_writes(finalbody, decls, out); for h in handlers { scan_writes(&h.body, decls, out); } }
            StmtKind::Match { cases, .. } => for c in cases { scan_writes(&c.body, decls, out); },
            _ => {}
        }
    }
}

/// Recursively collect all variables mutated via `nonlocal` inside any nested `FuncDef` (`#192`).
pub(super) fn collect_all_nested_nonlocal_writes(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { body, .. } =>
            {
                out.extend(collect_nonlocal_writes(body));
                collect_all_nested_nonlocal_writes(body, out);
            }
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                { collect_all_nested_nonlocal_writes(body, out); collect_all_nested_nonlocal_writes(orelse, out); }
            StmtKind::With { body, .. } | StmtKind::ClassDef { body, .. } => collect_all_nested_nonlocal_writes(body, out),
            StmtKind::Try { body, handlers, orelse, finalbody } => { collect_all_nested_nonlocal_writes(body, out); collect_all_nested_nonlocal_writes(orelse, out); collect_all_nested_nonlocal_writes(finalbody, out); for h in handlers { collect_all_nested_nonlocal_writes(&h.body, out); } }
            StmtKind::Match { cases, .. } => for c in cases { collect_all_nested_nonlocal_writes(&c.body, out); },
            _ => {}
        }
    }
}

/// Invalidate narrowed facts & mark loop writes for `nonlocal`/`global` vars on non-pure calls (`#192`, `#193`).
pub(crate) fn invalidate_call_vars(func: &Expr, ctx: &mut CheckContext)
{
    if !ctx.all_nonlocal_mutated.is_empty()
    {
        let drop_nl: Vec<String> = ctx.all_nonlocal_mutated.iter().cloned().collect();
        for dn in drop_nl { ctx.facts.var_types.remove(&dn); ctx.record_loop_write(&dn); }
    }
    if !ctx.module_deps.global_mutated.is_empty()
    {
        let targets: Vec<String> = match &func.kind
        {
            ExprKind::Name(fn_name) if ctx.module_deps.fn_deps.contains_key(fn_name) =>
                collect_reachable_globals(fn_name, &ctx.module_deps),
            _ => ctx.module_deps.global_mutated.iter().cloned().collect(),
        };
        for gn in targets { ctx.facts.var_types.remove(&gn); ctx.record_loop_write(&gn); }
    }
}

fn collect_reachable_globals(entry: &str, deps: &ModuleDeps) -> Vec<String>
{
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([entry.to_string()]);
    let mut out = HashSet::new();
    while let Some(cur) = queue.pop_front()
    {
        if !visited.insert(cur.clone()) { continue; }
        if let Some(ws) = deps.fn_global_writes.get(&cur) { out.extend(ws.iter().cloned()); }
        if let Some(ds) = deps.fn_deps.get(&cur)
        {
            for d in ds { if deps.fn_deps.contains_key(d) { queue.push_back(d.clone()); } }
        }
    }
    out.into_iter().collect()
}

/// Return `true` when `iter_expr` is statically guaranteed to yield at least one element (`#213`).
pub(super) fn is_statically_non_empty(iter_expr: &Expr) -> bool
{
    match &iter_expr.kind
    {
        ExprKind::List(vs) | ExprKind::Tuple(vs) | ExprKind::Set(vs) => !vs.is_empty(),
        ExprKind::Dict(es) => !es.is_empty(),
        ExprKind::Str(s) => !s.is_empty(),
        ExprKind::Bytes(b) => !b.is_empty(),
        ExprKind::Call { func, args, keywords } if keywords.is_empty() && matches!(&func.kind, ExprKind::Name(n) if n == "range") =>
        {
        let nums: Option<Vec<i64>> = args.iter().map(|a| match &a.kind { ExprKind::Int(s) => s.parse::<i64>().ok(), _ => None }).collect();
            match nums.as_deref()
            {
                Some([stop]) => *stop > 0,
                Some([start, stop]) => stop > start,
                Some([start, stop, step]) if *step != 0 => if *step > 0 { stop > start } else { start > stop },
                _ => false,
            }
        }
        _ => false,
    }
}
