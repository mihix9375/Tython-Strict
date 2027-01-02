//! Iterative `Drop` implementation for `Stmt` to guarantee O(1) stack usage.

use crate::syntax::_ast_drop::drain_exprs;
use crate::syntax::ast::{Expr, Stmt, StmtKind};

fn is_stmt_leaf(kind: &StmtKind) -> bool
{
    matches!(
        kind,
        StmtKind::Pass | StmtKind::Break | StmtKind::Continue | StmtKind::Import { .. }
            | StmtKind::ImportFrom { .. } | StmtKind::TypeAlias { .. }
            | StmtKind::Global(_) | StmtKind::Nonlocal(_)
    )
}

fn push_stmt_children(kind: StmtKind, stmts: &mut Vec<Stmt>, exprs: &mut Vec<Expr>)
{
    match kind
    {
        StmtKind::Import { .. } | StmtKind::ImportFrom { .. } | StmtKind::TypeAlias { .. }
        | StmtKind::Pass | StmtKind::Break | StmtKind::Continue
        | StmtKind::Global(_) | StmtKind::Nonlocal(_) => {}
        StmtKind::InterfaceDef { methods, .. } =>
        {
            for m in methods { for p in m.params { if let Some(d) = p.default { exprs.push(d); } } }
        }
        StmtKind::FuncDef { params, body, decorators, .. } =>
        {
            for p in params { if let Some(d) = p.default { exprs.push(d); } }
            exprs.extend(decorators);
            stmts.extend(body);
        }
        StmtKind::ClassDef { bases, keywords, methods, body, decorators, .. } =>
        {
            exprs.extend(bases);
            for (_, v) in keywords { exprs.push(v); }
            exprs.extend(decorators);
            stmts.extend(methods);
            stmts.extend(body);
        }
        StmtKind::VarDecl { value, .. } | StmtKind::Return { value } => { if let Some(e) = value { exprs.push(e); } }
        StmtKind::VarUnpack { target, value, .. } => { exprs.push(target); exprs.push(value); }
        StmtKind::AnnAssign { target, value, .. } => { exprs.push(target); if let Some(e) = value { exprs.push(e); } }
        StmtKind::Raise { exc, cause } =>
        {
            if let Some(e) = exc { exprs.push(e); }
            if let Some(c) = cause { exprs.push(c); }
        }
        StmtKind::Assert { test, msg } =>
        {
            exprs.push(test);
            if let Some(m) = msg { exprs.push(m); }
        }
        StmtKind::Del { targets } => exprs.extend(targets),
        StmtKind::Assign { target, value, .. } => { exprs.push(target); exprs.push(value); }
        StmtKind::AssignChain { targets, value } => { exprs.extend(targets); exprs.push(value); }
        StmtKind::With { items, body, .. } =>
        {
            for item in items
            {
                exprs.push(item.context);
                if let Some(t) = item.target { exprs.push(t); }
            }
            stmts.extend(body);
        }
        StmtKind::If { test, body, orelse } => { exprs.push(test); stmts.extend(body); stmts.extend(orelse); }
        StmtKind::While { test, body, orelse } => { exprs.push(test); stmts.extend(body); stmts.extend(orelse); }
        StmtKind::For { target, iter_expr, body, orelse, .. } =>
        {
            exprs.push(target);
            exprs.push(iter_expr);
            stmts.extend(body);
            stmts.extend(orelse);
        }
        StmtKind::Try { body, handlers, orelse, finalbody } =>
        {
            stmts.extend(body);
            for h in handlers
            {
                if let Some(e) = h.exc_type { exprs.push(e); }
                stmts.extend(h.body);
            }
            stmts.extend(orelse);
            stmts.extend(finalbody);
        }
        StmtKind::Match { subject, cases } =>
        {
            exprs.push(subject);
            for c in cases
            {
                if let Some(g) = c.guard { exprs.push(g); }
                stmts.extend(c.body);
            }
        }
        StmtKind::ExprStmt(e) => exprs.push(e),
    }
}

impl Drop for Stmt
{
    fn drop(&mut self)
    {
        if is_stmt_leaf(&self.kind) { return; }
        let kind = std::mem::replace(&mut self.kind, StmtKind::Pass);
        let mut stmts = Vec::new();
        let mut exprs = Vec::new();
        push_stmt_children(kind, &mut stmts, &mut exprs);
        while let Some(mut cur) = stmts.pop()
        {
            if is_stmt_leaf(&cur.kind) { continue; }
            let k = std::mem::replace(&mut cur.kind, StmtKind::Pass);
            push_stmt_children(k, &mut stmts, &mut exprs);
        }
        drain_exprs(exprs);
    }
}
