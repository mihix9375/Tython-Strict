//! Module-level definition order and transitive call-order dependency tracking (`#77`, `#103`).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, ModuleNode, Stmt, StmtKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::typesys::TType;

/// Tracks top-level names (for forward refs `#103`) and transitive call deps (for `#77`).
#[derive(Debug, Default, Clone)]
pub struct ModuleDeps
{
    pub top_names: HashSet<String>,
    pub fn_deps: HashMap<String, Vec<String>>,
}

impl ModuleDeps
{
    /// Scan top-level statements in `module` to collect `top_names` and per-function deps.
    pub fn from_module(module: &ModuleNode) -> Self
    {
        let mut out = Self::default();
        for stmt in &module.body
        {
            match &stmt.kind
            {
                StmtKind::FuncDef { name, .. } | StmtKind::ClassDef { name, .. }
                | StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. }
                | StmtKind::VarDecl { name, .. } => { out.top_names.insert(name.clone()); }
                StmtKind::Import { names } => for (n, a) in names
                {
                    if n != "*" { out.top_names.insert(a.as_deref().unwrap_or_else(|| n.split('.').next().unwrap_or(n)).to_string()); }
                },
                StmtKind::ImportFrom { names, .. } => for (n, a) in names
                {
                    if n != "*" { out.top_names.insert(a.as_deref().unwrap_or(n.as_str()).to_string()); }
                },
                _ => {}
            }
        }
        for stmt in &module.body
        {
            if let StmtKind::FuncDef { name, params, body, .. } = &stmt.kind
            {
                let mut locals = collect_fn_local_decls(body);
                locals.extend(params.iter().map(|p| p.name.clone()));
                let mut refs = HashSet::new();
                collect_block_refs(body, &locals, &out.top_names, &mut refs);
                refs.remove(name);
                out.fn_deps.insert(name.clone(), refs.into_iter().collect());
            }
        }
        out
    }
}

/// Check at top-level call time whether calling `func` transitively hits a not-yet-defined name (`#77`).
pub(crate) fn check_call_order(func: &Expr, _callee_t: &TType, span: Span, ctx: &mut CheckContext)
{
    let ExprKind::Name(entry) = &func.kind else { return; };
    if !ctx.module_deps.fn_deps.contains_key(entry) { return; }
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(entry.clone());
    queue.push_back(entry.clone());
    while let Some(cur) = queue.pop_front()
    {
        let Some(deps) = ctx.module_deps.fn_deps.get(&cur) else { continue; };
        for dep in deps
        {
            if !ctx.runtime_defined.contains(dep)
            {
                ctx.span_error(span, "TY202", format!("Function '{entry}' uses '{dep}' before its definition"));
                return;
            }
            if ctx.module_deps.fn_deps.contains_key(dep) && visited.insert(dep.clone()) { queue.push_back(dep.clone()); }
        }
    }
}

fn collect_block_refs(stmts: &[Stmt], locals: &HashSet<String>, top: &HashSet<String>, out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => collect_expr_refs(v, locals, top, out),
            StmtKind::Assign { target, value, op } =>
            {
                if op.is_some() { collect_expr_refs(target, locals, top, out); }
                collect_expr_refs(value, locals, top, out);
            }
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
            {
                collect_expr_refs(test, locals, top, out);
                collect_block_refs(body, locals, top, out);
                collect_block_refs(orelse, locals, top, out);
            }
            StmtKind::For { iter_expr, body, orelse, .. } =>
            {
                collect_expr_refs(iter_expr, locals, top, out);
                collect_block_refs(body, locals, top, out);
                collect_block_refs(orelse, locals, top, out);
            }
            StmtKind::With { items, body, .. } =>
            {
                for it in items { collect_expr_refs(&it.context, locals, top, out); }
                collect_block_refs(body, locals, top, out);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                collect_block_refs(body, locals, top, out);
                for h in handlers { collect_block_refs(&h.body, locals, top, out); }
                collect_block_refs(orelse, locals, top, out);
                collect_block_refs(finalbody, locals, top, out);
            }
            StmtKind::Match { subject, cases } =>
            {
                collect_expr_refs(subject, locals, top, out);
                for c in cases { if let Some(g) = &c.guard { collect_expr_refs(g, locals, top, out); } collect_block_refs(&c.body, locals, top, out); }
            }
            _ => {}
        }
    }
}

fn collect_expr_refs(e: &Expr, locals: &HashSet<String>, top: &HashSet<String>, out: &mut HashSet<String>)
{
    match &e.kind
    {
        ExprKind::Name(n) => if !locals.contains(n) && top.contains(n) { out.insert(n.clone()); },
        ExprKind::Attribute { value, .. } | ExprKind::Unary { operand: value, .. }
        | ExprKind::Await(value) | ExprKind::Starred(value) | ExprKind::NamedExpr { value, .. } => collect_expr_refs(value, locals, top, out),
        ExprKind::Binary { left, right, .. } => { collect_expr_refs(left, locals, top, out); collect_expr_refs(right, locals, top, out); }
        ExprKind::Call { func, args, keywords } =>
        {
            collect_expr_refs(func, locals, top, out);
            for a in args { collect_expr_refs(a, locals, top, out); }
            for (_, v) in keywords { collect_expr_refs(v, locals, top, out); }
        }
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { collect_expr_refs(v, locals, top, out); },
        ExprKind::Dict(entries) =>
        {
            for (k, v) in entries
            {
                if let Some(ke) = k { collect_expr_refs(ke, locals, top, out); }
                collect_expr_refs(v, locals, top, out);
            }
        }
        ExprKind::Compare { left, comparators, .. } => { collect_expr_refs(left, locals, top, out); for c in comparators { collect_expr_refs(c, locals, top, out); } }
        ExprKind::IfExp { test, body, orelse } => { collect_expr_refs(test, locals, top, out); collect_expr_refs(body, locals, top, out); collect_expr_refs(orelse, locals, top, out); }
        ExprKind::Subscript { value, slice } =>
        {
            collect_expr_refs(value, locals, top, out);
            if let SubscriptSlice::Index(i) = slice.as_ref() { collect_expr_refs(i, locals, top, out); }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: x, .. } = p { collect_expr_refs(x, locals, top, out); } },
        ExprKind::Lambda { body, params } =>
        {
            let mut l2 = locals.clone();
            for p in params { l2.insert(p.name.clone()); if let Some(d) = &p.default { collect_expr_refs(d, locals, top, out); } }
            collect_expr_refs(body, &l2, top, out);
        }
        _ => {}
    }
}
