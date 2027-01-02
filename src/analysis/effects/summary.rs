//! Unified closure write summaries, local-class nonlocal tracking, and transitive dependency BFS.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::dep_order::{find_dep_key, ModuleDeps};
use crate::analysis::effects::catalog::{visit_expr_implicit_dunders, visit_stmt_implicit_dunders};
use crate::analysis::scope::checks::collect_fn_local_decls;
use crate::analysis::ast_walk::{collect_pattern_names, collect_target_names, for_each_expr_child, for_each_stmt_block, for_each_stmt_expr};
use crate::syntax::ast::{Expr, ExprKind, ParamNode, Stmt, StmtKind, UnaryOp};
use crate::types::typesys::Primitive;

/// Conservative static classification of values written to a `nonlocal` or module `let` variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteValKind { Prim(Primitive), Any }

pub(crate) fn merge_write_kind(map: &mut HashMap<String, WriteValKind>, name: String, kind: WriteValKind)
{
    map.entry(name).and_modify(|cur| { if *cur != kind { *cur = WriteValKind::Any; } }).or_insert(kind);
}

pub(crate) fn write_kind_of_expr(e: &Expr) -> WriteValKind
{
    match &e.kind
    {
        ExprKind::Int(_) => WriteValKind::Prim(Primitive::Int),
        ExprKind::Unary { op: UnaryOp::Neg | UnaryOp::Pos, operand } if matches!(&operand.kind, ExprKind::Int(_)) => WriteValKind::Prim(Primitive::Int),
        ExprKind::Float(_) => WriteValKind::Prim(Primitive::Float), ExprKind::Str(_) | ExprKind::RawPyStr(_) => WriteValKind::Prim(Primitive::Str),
        ExprKind::Bool(_) => WriteValKind::Prim(Primitive::Bool), ExprKind::Bytes(_) => WriteValKind::Prim(Primitive::Bytes),
        ExprKind::NoneLit => WriteValKind::Prim(Primitive::None), _ => WriteValKind::Any,
    }
}

/// Per-function summary of nested `FuncDef` / local class writes, calls, and captured free-var reads.
#[derive(Debug, Default, Clone)]
pub(crate) struct ClosureFlow
{
    pub nonlocal_writers: HashMap<String, HashMap<String, WriteValKind>>, pub nested_calls: HashMap<String, HashSet<String>>,
    pub closure_reads: HashMap<String, HashSet<String>>, pub local_class_writers: HashMap<String, HashMap<String, WriteValKind>>,
    pub local_classes: HashSet<String>, pub local_class_bases: HashMap<String, Vec<String>>,
}

impl ClosureFlow
{
    pub fn from_body(body: &[Stmt], outer_names: &HashSet<String>, globals: &HashSet<String>) -> Self
    { let mut cf = Self::default(); scan_nested_defs(body, outer_names, globals, &mut cf); cf }
    pub fn knows_nested(&self, name: &str) -> bool
    { self.nested_calls.contains_key(name) || self.nonlocal_writers.contains_key(name) || self.closure_reads.contains_key(name) }
}

/// Transitive BFS over `deps.fn_deps`, following both `{d}.__init__` AND `{d}.__post_init__`.
pub(crate) fn reachable_deps(start: &str, deps: &ModuleDeps, pred: &impl Fn(&str) -> bool) -> bool
{
    let first = find_dep_key(start, deps).unwrap_or_else(|| start.to_string());
    let (mut vis, mut q) = (HashSet::new(), VecDeque::from([first]));
    while let Some(cur) = q.pop_front()
    {
        if !vis.insert(cur.clone()) { continue; }
        if pred(&cur) { return true; }
        if let Some(ds) = deps.fn_deps.get(&cur)
        {
            for d in ds
            {
                if let Some(k) = find_dep_key(d, deps) { q.push_back(k); }
                for hook in ["__init__", "__post_init__"] { if let Some(hk) = find_dep_key(&format!("{d}.{hook}"), deps) { q.push_back(hk); } }
            }
        }
    }
    false
}

fn scan_nested_defs(stmts: &[Stmt], outer: &HashSet<String>, globals: &HashSet<String>, cf: &mut ClosureFlow)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let (writes, calls, reads) = scan_fn_summary(params, body, outer, globals);
                if !writes.is_empty() { let ent = cf.nonlocal_writers.entry(name.clone()).or_default(); for (k, v) in writes { merge_write_kind(ent, k, v); } }
                cf.nested_calls.entry(name.clone()).or_default().extend(calls);
                if !reads.is_empty() { cf.closure_reads.entry(name.clone()).or_default().extend(reads); }
                let mut inner_outer = outer.clone();
                inner_outer.extend(params.iter().map(|p| p.name.clone()));
                inner_outer.extend(collect_fn_local_decls(body));
                scan_nested_defs(body, &inner_outer, globals, cf);
            }
            StmtKind::ClassDef { name: cls, bases, methods, body, .. } =>
            {
                cf.local_classes.insert(cls.clone());
                let bnames: Vec<String> = bases.iter().filter_map(|b| match &b.kind { ExprKind::Name(n) => Some(n.clone()), _ => None }).collect();
                if !bnames.is_empty() { let init_cs = cf.nested_calls.entry(format!("{cls}.__init__")).or_default(); for bn in &bnames { init_cs.insert(format!("{bn}.__init__")); init_cs.insert(format!("{bn}.__post_init__")); } cf.local_class_bases.insert(cls.clone(), bnames); }
                for m in methods
                {
                    if let StmtKind::FuncDef { name: mn, params, body: mb, .. } = &m.kind
                    {
                        let (ws, calls, reads) = scan_fn_summary(params, mb, outer, globals);
                        let mk = format!("{cls}.{mn}");
                        if !ws.is_empty() { let ent = cf.local_class_writers.entry(mk.clone()).or_default(); for (k, v) in ws { merge_write_kind(ent, k, v); } }
                        if !calls.is_empty() { cf.nested_calls.entry(mk.clone()).or_default().extend(calls); }
                        if !reads.is_empty() { cf.closure_reads.entry(mk).or_default().extend(reads); }
                        let mut io = outer.clone(); io.extend(params.iter().map(|p| p.name.clone())); io.extend(collect_fn_local_decls(mb));
                        scan_nested_defs(mb, &io, globals, cf);
                    }
                }
                for bs in body { if !matches!(&bs.kind, StmtKind::FuncDef { .. }) { scan_nested_defs(std::slice::from_ref(bs), outer, globals, cf); } }
            }
            _ => for_each_stmt_block(s, false, &mut |blk| scan_nested_defs(blk, outer, globals, cf)),
        }
    }
}

fn scan_fn_summary(params: &[ParamNode], body: &[Stmt], outer: &HashSet<String>, globals: &HashSet<String>) -> (HashMap<String, WriteValKind>, HashSet<String>, HashSet<String>)
{
    let mut locals: HashSet<String> = params.iter().map(|p| p.name.clone()).collect(); locals.extend(collect_fn_local_decls(body));
    let mut nl = HashSet::new(); collect_nl_decls(body, &mut nl);
    for o in outer { if !locals.contains(o) { nl.insert(o.clone()); } }
    for g in globals { if !locals.contains(g) && !outer.contains(g) { nl.insert(g.clone()); } }
    let (mut writes, mut calls, mut reads) = (HashMap::new(), HashSet::new(), HashSet::new());
    scan_outer_writes(body, &nl, &locals, outer, &mut writes, &mut calls, &mut reads); (writes, calls, reads)
}

fn collect_nl_decls(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Nonlocal(ns) | StmtKind::Global(ns) => out.extend(ns.iter().cloned()),
            _ => for_each_stmt_block(s, false, &mut |blk| collect_nl_decls(blk, out)),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_outer_writes(stmts: &[Stmt], nl: &HashSet<String>, locals: &HashSet<String>, outer: &HashSet<String>, writes: &mut HashMap<String, WriteValKind>, calls: &mut HashSet<String>, reads: &mut HashSet<String>)
{
    let mark = |t: &Expr, kind: WriteValKind, ws: &mut HashMap<String, WriteValKind>|
    {
        let mut ts = HashSet::new();
        collect_target_names(t, &mut ts);
        for x in ts { if nl.contains(&x) { merge_write_kind(ws, x, kind); } }
    };
    for s in stmts
    {
        visit_stmt_implicit_dunders(s, &mut |_, ds, _| { for d in ds { calls.insert(format!(".{d}")); } false });
        match &s.kind
        {
            StmtKind::Assign { target, value, op } =>
            {
                let k = if op.is_none() && matches!(&target.kind, ExprKind::Name(_)) { write_kind_of_expr(value) } else { WriteValKind::Any };
                mark(target, k, writes); scan_expr_refs(target, nl, locals, outer, writes, calls, reads); scan_expr_refs(value, nl, locals, outer, writes, calls, reads);
            }
            StmtKind::AssignChain { targets, value } =>
                { let k = write_kind_of_expr(value); for t in targets { mark(t, k, writes); } scan_expr_refs(value, nl, locals, outer, writes, calls, reads); }
            StmtKind::Del { targets } => for t in targets { mark(t, WriteValKind::Any, writes); },
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
                { mark(target, WriteValKind::Any, writes); scan_expr_refs(iter_expr, nl, locals, outer, writes, calls, reads); scan_outer_writes(body, nl, locals, outer, writes, calls, reads); scan_outer_writes(orelse, nl, locals, outer, writes, calls, reads); }
            StmtKind::With { items, body, .. } =>
                { for it in items { scan_expr_refs(&it.context, nl, locals, outer, writes, calls, reads); if let Some(t) = &it.target { mark(t, WriteValKind::Any, writes); } } scan_outer_writes(body, nl, locals, outer, writes, calls, reads); }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
                { scan_outer_writes(body, nl, locals, outer, writes, calls, reads); for h in handlers { if let Some(hn) = &h.name { if nl.contains(hn) { merge_write_kind(writes, hn.clone(), WriteValKind::Any); } } scan_outer_writes(&h.body, nl, locals, outer, writes, calls, reads); } scan_outer_writes(orelse, nl, locals, outer, writes, calls, reads); scan_outer_writes(finalbody, nl, locals, outer, writes, calls, reads); }
            StmtKind::Match { subject, cases } =>
                { scan_expr_refs(subject, nl, locals, outer, writes, calls, reads); for c in cases { if let Some(g) = &c.guard { scan_expr_refs(g, nl, locals, outer, writes, calls, reads); } let mut ps = HashSet::new(); collect_pattern_names(&c.pattern, &mut ps); for x in ps { if nl.contains(&x) { merge_write_kind(writes, x, WriteValKind::Any); } } scan_outer_writes(&c.body, nl, locals, outer, writes, calls, reads); } }
            StmtKind::FuncDef { params, body, .. } =>
            {
                let mut sub_d: HashSet<String> = params.iter().map(|p| p.name.clone()).collect(); sub_d.extend(collect_fn_local_decls(body));
                let mut sub_nl: HashSet<String> = nl.iter().filter(|n| !sub_d.contains(*n)).cloned().collect();
                let mut in_nl = HashSet::new(); collect_nl_decls(body, &mut in_nl);
                for n in in_nl { if !locals.contains(&n) { sub_nl.insert(n); } }
                let mut sub_l = locals.clone(); sub_l.extend(sub_d);
                scan_outer_writes(body, &sub_nl, &sub_l, outer, writes, calls, reads);
            }
            _ => { for_each_stmt_expr(s, &mut |e| scan_expr_refs(e, nl, locals, outer, writes, calls, reads)); for_each_stmt_block(s, false, &mut |blk| scan_outer_writes(blk, nl, locals, outer, writes, calls, reads)); }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_expr_refs(expr: &Expr, nl: &HashSet<String>, locals: &HashSet<String>, outer: &HashSet<String>, writes: &mut HashMap<String, WriteValKind>, calls: &mut HashSet<String>, reads: &mut HashSet<String>)
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Name(n) => { if !locals.contains(n) && outer.contains(n) { reads.insert(n.clone()); } if !locals.contains(n) { calls.insert(n.clone()); } }
            ExprKind::Attribute { attr, .. } => { calls.insert(format!(".{attr}")); }
            ExprKind::NamedExpr { target, value } => if nl.contains(target) { merge_write_kind(writes, target.clone(), write_kind_of_expr(value)); },
            _ => {}
        }
        visit_expr_implicit_dunders(cur, &|n| locals.contains(n), &mut |_, ds, _| { for d in ds { calls.insert(format!(".{d}")); } false });
        for_each_expr_child(cur, true, &mut |child| stack.push(child));
    }
}
