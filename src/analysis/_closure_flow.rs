//! Per-function closure call-graph, free-var reads, and write-kind classification (`#222`, `#224`, `#225`, `#227`).

use std::collections::{HashMap, HashSet};

use crate::analysis::_scope_checks::{collect_fn_local_decls, collect_target_names};
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};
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
        ExprKind::Float(_) => WriteValKind::Prim(Primitive::Float),
        ExprKind::Str(_) | ExprKind::RawPyStr(_) => WriteValKind::Prim(Primitive::Str),
        ExprKind::Bool(_) => WriteValKind::Prim(Primitive::Bool),
        ExprKind::Bytes(_) => WriteValKind::Prim(Primitive::Bytes),
        ExprKind::NoneLit => WriteValKind::Prim(Primitive::None),
        _ => WriteValKind::Any,
    }
}

/// Per-function summary of nested `FuncDef` writes, calls, aliases, and captured free-variable reads.
#[derive(Debug, Default, Clone)]
pub(crate) struct ClosureFlow
{
    pub nonlocal_writers: HashMap<String, HashMap<String, WriteValKind>>,
    pub nested_calls: HashMap<String, HashSet<String>>,
    pub closure_reads: HashMap<String, HashSet<String>>,
    pub fn_aliases: HashMap<String, String>,
}

impl ClosureFlow
{
    pub fn from_body(body: &[Stmt], outer_names: &HashSet<String>, globals: &HashSet<String>) -> Self
    {
        let mut cf = Self::default();
        scan_nested_defs(body, outer_names, globals, &mut cf);
        cf
    }

    pub fn knows_nested(&self, name: &str) -> bool
    {
        let r = self.resolve_alias(name);
        self.nested_calls.contains_key(r) || self.nonlocal_writers.contains_key(r) || self.closure_reads.contains_key(r)
    }

    pub fn resolve_alias<'a>(&'a self, mut name: &'a str) -> &'a str
    {
        for _ in 0..8
        {
            let Some(nxt) = self.fn_aliases.get(name) else { break; };
            name = nxt.as_str();
        }
        name
    }
}

fn scan_nested_defs(stmts: &[Stmt], outer: &HashSet<String>, globals: &HashSet<String>, cf: &mut ClosureFlow)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let mut locals: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                locals.extend(collect_fn_local_decls(body));
                let mut nl = HashSet::new();
                collect_nl_decls(body, &mut nl);
                for o in outer { if !locals.contains(o) { nl.insert(o.clone()); } }
                for g in globals { if !locals.contains(g) && !outer.contains(g) { nl.insert(g.clone()); } }
                let (mut writes, mut calls, mut reads) = (HashMap::new(), HashSet::new(), HashSet::new());
                scan_fn_body(body, &nl, &locals, outer, &mut writes, &mut calls, &mut reads);
                if !writes.is_empty() { let ent = cf.nonlocal_writers.entry(name.clone()).or_default(); for (k, v) in writes { merge_write_kind(ent, k, v); } }
                cf.nested_calls.entry(name.clone()).or_default().extend(calls);
                if !reads.is_empty() { cf.closure_reads.entry(name.clone()).or_default().extend(reads); }
                let mut inner_outer = outer.clone();
                inner_outer.extend(locals);
                scan_nested_defs(body, &inner_outer, globals, cf);
            }
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
                { scan_nested_defs(body, outer, globals, cf); scan_nested_defs(orelse, outer, globals, cf); }
            StmtKind::With { body, .. } | StmtKind::ClassDef { body, .. } => scan_nested_defs(body, outer, globals, cf),
            StmtKind::Try { body, handlers, orelse, finalbody } =>
                { scan_nested_defs(body, outer, globals, cf); for h in handlers { scan_nested_defs(&h.body, outer, globals, cf); } scan_nested_defs(orelse, outer, globals, cf); scan_nested_defs(finalbody, outer, globals, cf); }
            StmtKind::Match { cases, .. } => for c in cases { scan_nested_defs(&c.body, outer, globals, cf); },
            _ => {}
        }
    }
}

fn collect_nl_decls(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Nonlocal(ns) | StmtKind::Global(ns) => out.extend(ns.iter().cloned()),
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } => { collect_nl_decls(body, out); collect_nl_decls(orelse, out); }
            StmtKind::With { body, .. } => collect_nl_decls(body, out),
            StmtKind::Try { body, handlers, orelse, finalbody } => { collect_nl_decls(body, out); for h in handlers { collect_nl_decls(&h.body, out); } collect_nl_decls(orelse, out); collect_nl_decls(finalbody, out); }
            StmtKind::Match { cases, .. } => for c in cases { collect_nl_decls(&c.body, out); },
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_fn_body(stmts: &[Stmt], nl: &HashSet<String>, locals: &HashSet<String>, outer: &HashSet<String>, writes: &mut HashMap<String, WriteValKind>, calls: &mut HashSet<String>, reads: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, value, op } =>
            {
                if let ExprKind::Name(n) = &target.kind { if nl.contains(n) { merge_write_kind(writes, n.clone(), if op.is_none() { write_kind_of_expr(value) } else { WriteValKind::Any }); } }
                else { let mut ts = HashSet::new(); collect_target_names(target, &mut ts); for t in ts { if nl.contains(&t) { merge_write_kind(writes, t, WriteValKind::Any); } } }
                if op.is_some() { scan_expr_refs(target, nl, locals, outer, writes, calls, reads); }
                scan_expr_refs(value, nl, locals, outer, writes, calls, reads);
            }
            StmtKind::AssignChain { targets, value } =>
            {
                for t in targets { let mut ts = HashSet::new(); collect_target_names(t, &mut ts); for x in ts { if nl.contains(&x) { merge_write_kind(writes, x, write_kind_of_expr(value)); } } }
                scan_expr_refs(value, nl, locals, outer, writes, calls, reads);
            }
            StmtKind::Del { targets } => for t in targets { let mut ts = HashSet::new(); collect_target_names(t, &mut ts); for x in ts { if nl.contains(&x) { merge_write_kind(writes, x, WriteValKind::Any); } } },
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => scan_expr_refs(v, nl, locals, outer, writes, calls, reads),
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
                { scan_expr_refs(test, nl, locals, outer, writes, calls, reads); scan_fn_body(body, nl, locals, outer, writes, calls, reads); scan_fn_body(orelse, nl, locals, outer, writes, calls, reads); }
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
            {
                let mut ts = HashSet::new(); collect_target_names(target, &mut ts); for x in ts { if nl.contains(&x) { merge_write_kind(writes, x, WriteValKind::Any); } }
                scan_expr_refs(iter_expr, nl, locals, outer, writes, calls, reads); scan_fn_body(body, nl, locals, outer, writes, calls, reads); scan_fn_body(orelse, nl, locals, outer, writes, calls, reads);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
                { scan_fn_body(body, nl, locals, outer, writes, calls, reads); for h in handlers { scan_fn_body(&h.body, nl, locals, outer, writes, calls, reads); } scan_fn_body(orelse, nl, locals, outer, writes, calls, reads); scan_fn_body(finalbody, nl, locals, outer, writes, calls, reads); }
            StmtKind::With { items, body, .. } => { for it in items { scan_expr_refs(&it.context, nl, locals, outer, writes, calls, reads); } scan_fn_body(body, nl, locals, outer, writes, calls, reads); }
            StmtKind::Match { subject, cases } => { scan_expr_refs(subject, nl, locals, outer, writes, calls, reads); for c in cases { if let Some(g) = &c.guard { scan_expr_refs(g, nl, locals, outer, writes, calls, reads); } scan_fn_body(&c.body, nl, locals, outer, writes, calls, reads); } }
            StmtKind::Assert { test, msg } => { scan_expr_refs(test, nl, locals, outer, writes, calls, reads); if let Some(m) = msg { scan_expr_refs(m, nl, locals, outer, writes, calls, reads); } }
            StmtKind::Raise { exc, cause } => for e in [exc, cause].into_iter().flatten() { scan_expr_refs(e, nl, locals, outer, writes, calls, reads); },
            StmtKind::FuncDef { params, body, .. } =>
            {
                let mut sub_decls: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                sub_decls.extend(collect_fn_local_decls(body));
                let mut sub_nl: HashSet<String> = nl.iter().filter(|n| !sub_decls.contains(*n)).cloned().collect();
                let mut inner_nl = HashSet::new();
                collect_nl_decls(body, &mut inner_nl);
                for n in inner_nl { if !locals.contains(&n) { sub_nl.insert(n); } }
                let mut sub_locals = locals.clone();
                sub_locals.extend(sub_decls);
                scan_fn_body(body, &sub_nl, &sub_locals, outer, writes, calls, reads);
            }
            _ => {}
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
            ExprKind::NamedExpr { target, value } => { if nl.contains(target) { merge_write_kind(writes, target.clone(), write_kind_of_expr(value)); } stack.push(value); }
            ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand) | ExprKind::Attribute { value: operand, .. } => stack.push(operand),
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
            ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
            ExprKind::Call { func, args, keywords } => { stack.push(func); stack.extend(args.iter()); for (_, v) in keywords { stack.push(v); } }
            ExprKind::Subscript { value, slice } => { stack.push(value); match slice.as_ref() { SubscriptSlice::Index(i) => stack.push(i), SubscriptSlice::Slice { lower, upper, step } => stack.extend([lower, upper, step].into_iter().flatten().map(Box::as_ref)) } }
            ExprKind::Dict(es) => for (k, v) in es { if let Some(ke) = k { stack.push(ke); } stack.push(v); },
            ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: e, .. } = p { stack.push(e); } },
            ExprKind::Lambda { body, .. } => stack.push(body),
            ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } => { stack.push(elt); for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); } }
            ExprKind::DictComp { key, value, generators } => { stack.push(key); stack.push(value); for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); } }
            _ => {}
        }
    }
}