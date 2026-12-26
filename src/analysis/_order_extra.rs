//! Global-write tracking, call-site invalidation, nested nonlocal scan, and static non-empty check (`#192`, `#193`, `#213`).

use std::collections::{HashMap, HashSet};

use crate::analysis::_closure_flow::{merge_write_kind, write_kind_of_expr, WriteValKind};
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, Stmt, StmtKind};

/// Collect module-level `let` variables written in top-level functions and class methods (`#193`, `#225`).
pub(super) fn collect_global_writes(
    module: &ModuleNode,
) -> (HashSet<String>, HashMap<String, HashMap<String, WriteValKind>>)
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
                if !ws.is_empty() { all.extend(ws.keys().cloned()); by_fn.insert(name.clone(), ws); }
            }
            StmtKind::ClassDef { name: cls, methods, .. } =>
            {
                for m in methods
                {
                    if let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind
                    {
                        let ws = collect_fn_globals(params, body, &top_lets);
                        if !ws.is_empty() { all.extend(ws.keys().cloned()); by_fn.insert(format!("{cls}.{mn}"), ws); }
                    }
                }
            }
            _ => {}
        }
    }
    (all, by_fn)
}

fn collect_fn_globals(params: &[crate::syntax::ast::ParamNode], stmts: &[Stmt], top_lets: &HashSet<String>) -> HashMap<String, WriteValKind>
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

fn scan_writes(stmts: &[Stmt], decls: &HashSet<String>, out: &mut HashMap<String, WriteValKind>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, value, op } =>
                mark_target(target, decls, if op.is_none() { write_kind_of_expr(value) } else { WriteValKind::Any }, out),
            StmtKind::AssignChain { targets, value } =>
                for t in targets { mark_target(t, decls, write_kind_of_expr(value), out); },
            StmtKind::Del { targets } => for t in targets { mark_target(t, decls, WriteValKind::Any, out); },
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } =>
                { scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::For { target, body, orelse, .. } =>
                { mark_target(target, decls, WriteValKind::Any, out); scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::With { body, .. } => scan_writes(body, decls, out),
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_writes(body, decls, out); scan_writes(orelse, decls, out); scan_writes(finalbody, decls, out); for h in handlers { scan_writes(&h.body, decls, out); } }
            StmtKind::Match { cases, .. } => for c in cases { scan_writes(&c.body, decls, out); },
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
