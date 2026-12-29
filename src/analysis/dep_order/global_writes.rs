//! Global-write tracking, call-site invalidation, and static non-empty check (`#192`, `#193`, `#213`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::ast_walk::for_each_expr_child;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::dep_order::ModuleDeps;
use crate::analysis::effects::{merge_write_kind, write_kind_of_expr, WriteValKind};
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, ParamNode, Stmt, StmtKind, VarKind};

/// Collect local class definitions and their base names (including generic bases like `Base[T]`).
pub(super) fn scan_class_bases(stmts: &[Stmt], out: &mut HashMap<String, Vec<String>>)
{
    for stmt in stmts
    {
        match &stmt.kind
        {
            StmtKind::ClassDef { name: cls, bases, .. } =>
            {
                let bs: Vec<String> = bases.iter().filter_map(|b| match &b.kind { ExprKind::Name(n) if n != "object" && n != "Generic" => Some(n.clone()), ExprKind::Subscript { value, .. } => match &value.kind { ExprKind::Name(n) if n != "object" && n != "Generic" => Some(n.clone()), _ => None }, _ => None }).collect();
                out.insert(cls.clone(), bs);
            }
            StmtKind::If { body, orelse, .. } => { scan_class_bases(body, out); scan_class_bases(orelse, out); }
            _ => {}
        }
    }
}

/// Return `true` only if `cls` and all of its transitive bases are defined locally or built-in exceptions.
pub(crate) fn is_fully_local_class(cls: &str, deps: &ModuleDeps) -> bool
{
    if !deps.class_bases.contains_key(cls) { return false; }
    let (mut vis, mut q) = (HashSet::new(), VecDeque::from([cls.to_string()]));
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        let Some(bases) = deps.class_bases.get(&cur) else { return false; };
        for b in bases
        {
            if matches!(b.as_str(), "object" | "Exception" | "BaseException") || EXCEPTION_NAMES.contains(&b.as_str()) { continue; }
            if !deps.class_bases.contains_key(b) { return false; }
            q.push_back(b.clone());
        }
    }
    true
}

fn collect_top_lets(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { kind: VarKind::Let, name, .. } => { out.insert(name.clone()); }
            StmtKind::If { body, orelse, .. } => { collect_top_lets(body, out); collect_top_lets(orelse, out); }
            _ => {}
        }
    }
}

fn collect_top_writers(stmts: &[Stmt], top_lets: &HashSet<String>, all: &mut HashSet<String>, by_fn: &mut HashMap<String, HashMap<String, WriteValKind>>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } => { let ws = collect_fn_globals(params, body, top_lets); if !ws.is_empty() { all.extend(ws.keys().cloned()); by_fn.insert(name.clone(), ws); } }
            StmtKind::ClassDef { name: cls, methods, body, .. } =>
            {
                for m in methods { if let StmtKind::FuncDef { name: mn, params, body: mb, .. } = &m.kind { let ws = collect_fn_globals(params, mb, top_lets); if !ws.is_empty() { all.extend(ws.keys().cloned()); by_fn.insert(format!("{cls}.{mn}"), ws); } } }
                for bs in body { if !matches!(&bs.kind, StmtKind::FuncDef { .. }) { collect_top_writers(std::slice::from_ref(bs), top_lets, all, by_fn); } }
            }
            StmtKind::If { body, orelse, .. } => { collect_top_writers(body, top_lets, all, by_fn); collect_top_writers(orelse, top_lets, all, by_fn); }
            _ => {}
        }
    }
}

/// Collect module-level `let` variables written in top-level functions and class methods (`#193`, `#225`).
pub(super) fn collect_global_writes(module: &ModuleNode) -> (HashSet<String>, HashMap<String, HashMap<String, WriteValKind>>)
{
    let mut top_lets = HashSet::new();
    collect_top_lets(&module.body, &mut top_lets);
    let (mut all, mut by_fn) = (HashSet::new(), HashMap::new());
    collect_top_writers(&module.body, &top_lets, &mut all, &mut by_fn);
    (all, by_fn)
}

fn collect_fn_globals(params: &[ParamNode], stmts: &[Stmt], top_lets: &HashSet<String>) -> HashMap<String, WriteValKind>
{
    let mut decls = HashSet::new();
    let mut shadowed: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
    scan_global_decls(stmts, &mut decls, &mut shadowed);
    for t in top_lets { if !shadowed.contains(t) { decls.insert(t.clone()); } }
    if decls.is_empty() { return HashMap::new(); }
    let mut writes = HashMap::new();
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

fn mark_target(t: &Expr, decls: &HashSet<String>, kind: WriteValKind, out: &mut HashMap<String, WriteValKind>)
{
    match &t.kind
    {
        ExprKind::Name(n) if decls.contains(n) => merge_write_kind(out, n.clone(), kind),
        ExprKind::Tuple(es) | ExprKind::List(es) => for e in es { mark_target(e, decls, WriteValKind::Any, out); },
        ExprKind::Starred(i) => mark_target(i, decls, WriteValKind::Any, out),
        _ => {}
    }
}

fn scan_expr_walrus(root: &Expr, decls: &HashSet<String>, out: &mut HashMap<String, WriteValKind>)
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        if let ExprKind::NamedExpr { target, value } = &cur.kind { if decls.contains(target) { merge_write_kind(out, target.clone(), write_kind_of_expr(value)); } }
        for_each_expr_child(cur, false, &mut |c| stack.push(c));
    }
}

fn scan_writes(stmts: &[Stmt], decls: &HashSet<String>, out: &mut HashMap<String, WriteValKind>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, value, op } => { mark_target(target, decls, if op.is_none() { write_kind_of_expr(value) } else { WriteValKind::Any }, out); scan_expr_walrus(target, decls, out); scan_expr_walrus(value, decls, out); }
            StmtKind::AssignChain { targets, value } => { for t in targets { mark_target(t, decls, write_kind_of_expr(value), out); scan_expr_walrus(t, decls, out); } scan_expr_walrus(value, decls, out); }
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => scan_expr_walrus(v, decls, out),
            StmtKind::Assert { test, msg } => { scan_expr_walrus(test, decls, out); if let Some(m) = msg { scan_expr_walrus(m, decls, out); } }
            StmtKind::Raise { exc, cause } => for e in [exc, cause].into_iter().flatten() { scan_expr_walrus(e, decls, out); },
            StmtKind::Del { targets } => for t in targets { mark_target(t, decls, WriteValKind::Any, out); },
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
                { scan_expr_walrus(test, decls, out); scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
                { scan_expr_walrus(iter_expr, decls, out); mark_target(target, decls, WriteValKind::Any, out); scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::With { items, body, .. } => { for it in items { scan_expr_walrus(&it.context, decls, out); } scan_writes(body, decls, out); }
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_writes(body, decls, out); scan_writes(orelse, decls, out); scan_writes(finalbody, decls, out); for h in handlers { scan_writes(&h.body, decls, out); } }
            StmtKind::Match { subject, cases } => { scan_expr_walrus(subject, decls, out); for c in cases { if let Some(g) = &c.guard { scan_expr_walrus(g, decls, out); } scan_writes(&c.body, decls, out); } }
            StmtKind::ClassDef { bases, decorators, body, .. } =>
            {
                for e in bases.iter().chain(decorators.iter()) { scan_expr_walrus(e, decls, out); }
                scan_writes(body, decls, out);
            }
            StmtKind::FuncDef { params, body, .. } =>
            {
                let mut inner_g = HashSet::new();
                let mut inner_sh: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                scan_global_decls(body, &mut inner_g, &mut inner_sh);
                for d in decls { if !inner_sh.contains(d) { inner_g.insert(d.clone()); } }
                scan_writes(body, &inner_g, out);
            }
            _ => {}
        }
    }
}

/// Return `true` when `iter_expr` is statically guaranteed to yield at least one element (`#213`).
pub(crate) fn is_statically_non_empty(iter_expr: &Expr) -> bool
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
