//! Detects reads of uninitialized required instance fields inside `__init__` (`#76`).

use std::collections::HashSet;

use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};

pub(crate) fn check_read_in_stmt(
    stmt: &Stmt, self_name: &str, assigned: &HashSet<String>, req_own: &[&str], ctx: &mut CheckContext,
)
{
    match &stmt.kind
    {
        StmtKind::Assign { target, value, op } =>
        {
            if op.is_some() { check_expr_reads(target, self_name, assigned, req_own, ctx); }
            else { check_target_base_reads(target, self_name, assigned, req_own, ctx); }
            check_expr_reads(value, self_name, assigned, req_own, ctx);
        }
        StmtKind::AssignChain { targets, value } =>
        {
            for t in targets { check_target_base_reads(t, self_name, assigned, req_own, ctx); }
            check_expr_reads(value, self_name, assigned, req_own, ctx);
        }
        StmtKind::VarDecl { value: Some(v), .. } => check_expr_reads(v, self_name, assigned, req_own, ctx),
        StmtKind::ExprStmt(e) | StmtKind::Return { value: Some(e) } => check_expr_reads(e, self_name, assigned, req_own, ctx),
        StmtKind::Raise { exc, cause } =>
        {
            if let Some(e) = exc { check_expr_reads(e, self_name, assigned, req_own, ctx); }
            if let Some(c) = cause { check_expr_reads(c, self_name, assigned, req_own, ctx); }
        }
        StmtKind::Assert { test, msg } =>
        {
            check_expr_reads(test, self_name, assigned, req_own, ctx);
            if let Some(m) = msg { check_expr_reads(m, self_name, assigned, req_own, ctx); }
        }
        StmtKind::If { test, .. } | StmtKind::While { test, .. } => check_expr_reads(test, self_name, assigned, req_own, ctx),
        StmtKind::For { iter_expr, .. } => check_expr_reads(iter_expr, self_name, assigned, req_own, ctx),
        StmtKind::Match { subject, .. } => check_expr_reads(subject, self_name, assigned, req_own, ctx),
        StmtKind::With { items, .. } => for it in items { check_expr_reads(&it.context, self_name, assigned, req_own, ctx); },
        StmtKind::Del { targets } => for t in targets { check_target_base_reads(t, self_name, assigned, req_own, ctx); },
        _ => {}
    }
}

fn check_target_base_reads(target: &Expr, self_name: &str, assigned: &HashSet<String>, req_own: &[&str], ctx: &mut CheckContext)
{
    match &target.kind
    {
        ExprKind::Attribute { value, .. } =>
        {
            if !matches!(&value.kind, ExprKind::Name(n) if n == self_name)
            {
                check_expr_reads(value, self_name, assigned, req_own, ctx);
            }
        }
        ExprKind::Subscript { value, slice } =>
        {
            check_expr_reads(value, self_name, assigned, req_own, ctx);
            if let SubscriptSlice::Index(idx) = slice.as_ref()
            {
                check_expr_reads(idx, self_name, assigned, req_own, ctx);
            }
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) => for e in elts { check_target_base_reads(e, self_name, assigned, req_own, ctx); },
        ExprKind::Starred(inner) => check_target_base_reads(inner, self_name, assigned, req_own, ctx),
        _ => {}
    }
}

pub(crate) fn check_expr_reads(
    expr: &Expr, self_name: &str, assigned: &HashSet<String>, req_own: &[&str], ctx: &mut CheckContext,
)
{
    match &expr.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            if matches!(&value.kind, ExprKind::Name(n) if n == self_name)
            {
                if req_own.contains(&attr.as_str()) && !assigned.contains(attr.as_str())
                {
                    ctx.expr_error(expr, "TY204", format!("Field '{self_name}.{attr}' read before initialization in '__init__'"));
                }
                return;
            }
            check_expr_reads(value, self_name, assigned, req_own, ctx);
        }
        ExprKind::Call { func, args, keywords } =>
        {
            check_expr_reads(func, self_name, assigned, req_own, ctx);
            for a in args { check_expr_reads(a, self_name, assigned, req_own, ctx); }
            for (_, v) in keywords { check_expr_reads(v, self_name, assigned, req_own, ctx); }
        }
        ExprKind::Binary { left, right, .. } =>
        {
            check_expr_reads(left, self_name, assigned, req_own, ctx);
            check_expr_reads(right, self_name, assigned, req_own, ctx);
        }
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand)
        | ExprKind::NamedExpr { value: operand, .. } => check_expr_reads(operand, self_name, assigned, req_own, ctx),
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { check_expr_reads(v, self_name, assigned, req_own, ctx); },
        ExprKind::Dict(entries) =>
        {
            for (k, v) in entries
            {
                if let Some(ke) = k { check_expr_reads(ke, self_name, assigned, req_own, ctx); }
                check_expr_reads(v, self_name, assigned, req_own, ctx);
            }
        }
        ExprKind::Compare { left, comparators, .. } =>
        {
            check_expr_reads(left, self_name, assigned, req_own, ctx);
            for c in comparators { check_expr_reads(c, self_name, assigned, req_own, ctx); }
        }
        ExprKind::IfExp { test, body, orelse } =>
        {
            check_expr_reads(test, self_name, assigned, req_own, ctx);
            check_expr_reads(body, self_name, assigned, req_own, ctx);
            check_expr_reads(orelse, self_name, assigned, req_own, ctx);
        }
        ExprKind::Subscript { value, slice } =>
        {
            check_expr_reads(value, self_name, assigned, req_own, ctx);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => check_expr_reads(i, self_name, assigned, req_own, ctx),
                SubscriptSlice::Slice { lower, upper, step } =>
                {
                    if let Some(l) = lower { check_expr_reads(l, self_name, assigned, req_own, ctx); }
                    if let Some(u) = upper { check_expr_reads(u, self_name, assigned, req_own, ctx); }
                    if let Some(s) = step { check_expr_reads(s, self_name, assigned, req_own, ctx); }
                }
            }
        }
        ExprKind::FString { parts } => for p in parts
        {
            if let FStringPart::Interp { expr: e, .. } = p { check_expr_reads(e, self_name, assigned, req_own, ctx); }
        },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            check_expr_reads(elt, self_name, assigned, req_own, ctx);
            for g in generators
            {
                check_expr_reads(&g.iter, self_name, assigned, req_own, ctx);
                for cond in &g.ifs { check_expr_reads(cond, self_name, assigned, req_own, ctx); }
            }
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            check_expr_reads(key, self_name, assigned, req_own, ctx);
            check_expr_reads(value, self_name, assigned, req_own, ctx);
            for g in generators
            {
                check_expr_reads(&g.iter, self_name, assigned, req_own, ctx);
                for cond in &g.ifs { check_expr_reads(cond, self_name, assigned, req_own, ctx); }
            }
        }
        _ => {}
    }
}
