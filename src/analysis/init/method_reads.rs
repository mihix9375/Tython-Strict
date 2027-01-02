//! Method-level `self.<attr>` read tracking and indirect call resolution for `__init__` (`#195`, `#196`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::dep_order::ModuleDeps;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, ModuleNode, Stmt, StmtKind, SubscriptSlice};

/// Scan all class methods in `module` to collect direct `self.<attr>` reads and `self.<m>()` calls.
pub(crate) fn collect_class_method_reads(
    module: &ModuleNode,
) -> (HashMap<String, HashSet<String>>, HashMap<String, HashSet<String>>)
{
    let (mut reads, mut calls) = (HashMap::new(), HashMap::new());
    for stmt in &module.body
    {
        let StmtKind::ClassDef { name: cls, methods, .. } = &stmt.kind else { continue; };
        for m in methods
        {
            let StmtKind::FuncDef { name: mn, params, body, .. } = &m.kind else { continue; };
            let self_name = params.first().map_or("self", |p| p.name.as_str());
            let (mut rset, mut cset) = (HashSet::new(), HashSet::new());
            collect_stmt_self_refs(body, self_name, &mut rset, &mut cset);
            let key = format!("{cls}.{mn}");
            reads.insert(key.clone(), rset);
            calls.insert(key, cset);
        }
    }
    (reads, calls)
}

/// Collect `self.<attr>` reads and `self.<m>()` calls inside statements (including lambdas and nested defs).
pub(super) fn collect_stmt_self_refs(
    stmts: &[Stmt], self_name: &str, reads: &mut HashSet<String>, calls: &mut HashSet<String>,
)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } =>
                collect_expr_self_refs(v, self_name, reads, calls),
            StmtKind::Assign { target, value, op } =>
            {
                if op.is_some() { collect_expr_self_refs(target, self_name, reads, calls); }
                else if let ExprKind::Subscript { value: base, slice } = &target.kind
                {
                    collect_expr_self_refs(base, self_name, reads, calls);
                    if let SubscriptSlice::Index(i) = slice.as_ref() { collect_expr_self_refs(i, self_name, reads, calls); }
                }
                collect_expr_self_refs(value, self_name, reads, calls);
            }
            StmtKind::AnnAssign { target, value, .. } =>
            {
                if let ExprKind::Subscript { value: base, slice } = &target.kind
                {
                    collect_expr_self_refs(base, self_name, reads, calls);
                    if let SubscriptSlice::Index(i) = slice.as_ref() { collect_expr_self_refs(i, self_name, reads, calls); }
                }
                if let Some(v) = value { collect_expr_self_refs(v, self_name, reads, calls); }
            }
            StmtKind::AssignChain { targets, value } =>
            {
                for t in targets { collect_expr_self_refs(t, self_name, reads, calls); }
                collect_expr_self_refs(value, self_name, reads, calls);
            }
            StmtKind::Assert { test, msg } => { collect_expr_self_refs(test, self_name, reads, calls); if let Some(m) = msg { collect_expr_self_refs(m, self_name, reads, calls); } }
            StmtKind::Raise { exc, cause } => { if let Some(e) = exc { collect_expr_self_refs(e, self_name, reads, calls); } if let Some(c) = cause { collect_expr_self_refs(c, self_name, reads, calls); } }
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } => { collect_expr_self_refs(test, self_name, reads, calls); collect_stmt_self_refs(body, self_name, reads, calls); collect_stmt_self_refs(orelse, self_name, reads, calls); }
            StmtKind::For { iter_expr, body, orelse, .. } => { collect_expr_self_refs(iter_expr, self_name, reads, calls); collect_stmt_self_refs(body, self_name, reads, calls); collect_stmt_self_refs(orelse, self_name, reads, calls); }
            StmtKind::With { items, body, .. } => { for it in items { collect_expr_self_refs(&it.context, self_name, reads, calls); } collect_stmt_self_refs(body, self_name, reads, calls); }
            StmtKind::Try { body, handlers, orelse, finalbody } => { collect_stmt_self_refs(body, self_name, reads, calls); for h in handlers { collect_stmt_self_refs(&h.body, self_name, reads, calls); } collect_stmt_self_refs(orelse, self_name, reads, calls); collect_stmt_self_refs(finalbody, self_name, reads, calls); }
            StmtKind::Match { subject, cases } => { collect_expr_self_refs(subject, self_name, reads, calls); for c in cases { if let Some(g) = &c.guard { collect_expr_self_refs(g, self_name, reads, calls); } collect_stmt_self_refs(&c.body, self_name, reads, calls); } }
            StmtKind::FuncDef { body, .. } => collect_stmt_self_refs(body, self_name, reads, calls),
            _ => {}
        }
    }
}

fn collect_expr_self_refs(
    expr: &Expr, self_name: &str, reads: &mut HashSet<String>, calls: &mut HashSet<String>,
)
{
    match &expr.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            if matches!(&value.kind, ExprKind::Name(n) if n == self_name) { reads.insert(attr.clone()); calls.insert(attr.clone()); }
            else { collect_expr_self_refs(value, self_name, reads, calls); }
        }
        ExprKind::Call { func, args, keywords } =>
        {
            if let ExprKind::Attribute { value, attr } = &func.kind
            {
                if matches!(&value.kind, ExprKind::Name(n) if n == self_name) { calls.insert(attr.clone()); }
                else { collect_expr_self_refs(func, self_name, reads, calls); }
            }
            else if let ExprKind::Name(bn) = &func.kind
            {
                if args.first().is_some_and(|a| matches!(&a.kind, ExprKind::Name(n) if n == self_name))
                {
                    for d in builtin_self_dunders(bn) { calls.insert((*d).to_string()); }
                }
            }
            else { collect_expr_self_refs(func, self_name, reads, calls); }
            for a in args { collect_expr_self_refs(a, self_name, reads, calls); }
            for (_, v) in keywords { collect_expr_self_refs(v, self_name, reads, calls); }
        }
        ExprKind::Lambda { body, .. } => collect_expr_self_refs(body, self_name, reads, calls),
        ExprKind::Binary { left, right, .. } => { collect_expr_self_refs(left, self_name, reads, calls); collect_expr_self_refs(right, self_name, reads, calls); }
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Yield(Some(operand))
        | ExprKind::YieldFrom(operand) | ExprKind::Starred(operand)
        | ExprKind::NamedExpr { value: operand, .. } => collect_expr_self_refs(operand, self_name, reads, calls),
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { collect_expr_self_refs(v, self_name, reads, calls); },
        ExprKind::Dict(entries) => for (k, v) in entries
        {
            if let Some(ke) = k { collect_expr_self_refs(ke, self_name, reads, calls); }
            collect_expr_self_refs(v, self_name, reads, calls);
        },
        ExprKind::Compare { left, comparators, .. } => { collect_expr_self_refs(left, self_name, reads, calls); for c in comparators { collect_expr_self_refs(c, self_name, reads, calls); } }
        ExprKind::IfExp { test, body, orelse } => { collect_expr_self_refs(test, self_name, reads, calls); collect_expr_self_refs(body, self_name, reads, calls); collect_expr_self_refs(orelse, self_name, reads, calls); }
        ExprKind::Subscript { value, slice } =>
        {
            collect_expr_self_refs(value, self_name, reads, calls);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => collect_expr_self_refs(i, self_name, reads, calls),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { collect_expr_self_refs(p, self_name, reads, calls); },
            }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: e, .. } = p { collect_expr_self_refs(e, self_name, reads, calls); } },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            collect_expr_self_refs(elt, self_name, reads, calls);
            for g in generators { collect_expr_self_refs(&g.iter, self_name, reads, calls); for c in &g.ifs { collect_expr_self_refs(c, self_name, reads, calls); } }
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            collect_expr_self_refs(key, self_name, reads, calls); collect_expr_self_refs(value, self_name, reads, calls);
            for g in generators { collect_expr_self_refs(&g.iter, self_name, reads, calls); for c in &g.ifs { collect_expr_self_refs(c, self_name, reads, calls); } }
        }
        _ => {}
    }
}

pub(super) fn builtin_self_dunders(name: &str) -> &'static [&'static str]
{
    match name
    {
        "len" => &["__len__"], "str" => &["__str__", "__repr__"], "repr" => &["__repr__"],
        "bool" => &["__bool__", "__len__"], "abs" => &["__abs__"], "hash" => &["__hash__"],
        _ => &[],
    }
}

fn find_method_key(cls_name: &str, method: &str, deps: &ModuleDeps) -> Option<String>
{
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([cls_name.to_string()]);
    while let Some(cur) = queue.pop_front()
    {
        if !visited.insert(cur.clone()) { continue; }
        let k = format!("{cur}.{method}");
        if deps.method_self_reads.contains_key(&k) { return Some(k); }
        if let Some(bases) = deps.class_bases.get(&cur) { for b in bases { queue.push_back(b.clone()); } }
    }
    None
}

/// Transitively resolve all `self.<field>` attributes read by `cls_name.method()` (including base classes).
pub(super) fn resolve_transitive_self_reads(cls_name: &str, method: &str, deps: &ModuleDeps) -> HashSet<String>
{
    let mut out = HashSet::new();
    let mut visited = HashSet::new();
    let Some(start) = find_method_key(cls_name, method, deps) else { return out; };
    let mut queue = VecDeque::from([start]);
    while let Some(cur) = queue.pop_front()
    {
        if !visited.insert(cur.clone()) { continue; }
        if let Some(rs) = deps.method_self_reads.get(&cur) { out.extend(rs.iter().cloned()); }
        let owner = cur.split('.').next().unwrap_or(cls_name);
        if let Some(cs) = deps.method_self_calls.get(&cur)
        {
            for cm in cs { if let Some(next_k) = find_method_key(owner, cm, deps) { queue.push_back(next_k); } }
        }
    }
    out
}
