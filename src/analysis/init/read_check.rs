//! Detects reads of uninitialized required instance fields inside `__init__` (`#76`).

use std::collections::{HashMap, HashSet};

use crate::analysis::init::method_reads::{builtin_self_dunders, resolve_transitive_self_reads};
use crate::analysis::init::InitCtx;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};

pub(super) fn check_read_in_stmt(
    stmt: &Stmt, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ic: &mut InitCtx<'_>,
)
{
    let chk = |e: &Expr, c: &mut InitCtx<'_>| check_expr_reads(e, self_name, cls_name, assigned, req_own, nested, c);
    match &stmt.kind
    {
        StmtKind::Assign { target, value, op } =>
        {
            if op.is_some() { chk(target, ic); }
            else { check_target_base_reads(target, self_name, cls_name, assigned, req_own, nested, ic); }
            chk(value, ic);
        }
        StmtKind::AnnAssign { target, value, .. } =>
        {
            check_target_base_reads(target, self_name, cls_name, assigned, req_own, nested, ic);
            if let Some(v) = value { chk(v, ic); }
        }
        StmtKind::AssignChain { targets, value } =>
        {
            for t in targets { check_target_base_reads(t, self_name, cls_name, assigned, req_own, nested, ic); }
            chk(value, ic);
        }
        StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => chk(v, ic),
        StmtKind::Raise { exc, cause } => { if let Some(e) = exc { chk(e, ic); } if let Some(c) = cause { chk(c, ic); } }
        StmtKind::Assert { test, msg } => { chk(test, ic); if let Some(m) = msg { chk(m, ic); } }
        StmtKind::If { test, .. } | StmtKind::While { test, .. } => chk(test, ic),
        StmtKind::For { iter_expr, .. } => chk(iter_expr, ic),
        StmtKind::Match { subject, .. } => chk(subject, ic),
        StmtKind::With { items, .. } => for it in items { chk(&it.context, ic); },
        StmtKind::Del { targets } => for t in targets { check_target_base_reads(t, self_name, cls_name, assigned, req_own, nested, ic); },
        _ => {}
    }
}

fn check_target_base_reads(
    target: &Expr, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ic: &mut InitCtx<'_>,
)
{
    match &target.kind
    {
        ExprKind::Attribute { value, .. } => if !matches!(&value.kind, ExprKind::Name(n) if n == self_name) { check_expr_reads(value, self_name, cls_name, assigned, req_own, nested, ic); },
        ExprKind::Subscript { value, slice } =>
        {
            check_expr_reads(value, self_name, cls_name, assigned, req_own, nested, ic);
            if let SubscriptSlice::Index(idx) = slice.as_ref() { check_expr_reads(idx, self_name, cls_name, assigned, req_own, nested, ic); }
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) => for e in elts { check_target_base_reads(e, self_name, cls_name, assigned, req_own, nested, ic); },
        ExprKind::Starred(inner) => check_target_base_reads(inner, self_name, cls_name, assigned, req_own, nested, ic),
        _ => {}
    }
}

fn check_expr_reads(
    expr: &Expr, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ic: &mut InitCtx<'_>,
)
{
    let chk = |e: &Expr, c: &mut InitCtx<'_>| check_expr_reads(e, self_name, cls_name, assigned, req_own, nested, c);
    match &expr.kind
    {
        ExprKind::Attribute { value, attr } =>
        {
            if matches!(&value.kind, ExprKind::Name(n) if n == self_name)
            {
                if req_own.contains(&attr.as_str()) && !assigned.contains(attr.as_str())
                {
                    ic.expr_error(expr, "TY204", format!("Field '{self_name}.{attr}' read before initialization in '__init__'"));
                }
                else
                {
                    for f in resolve_transitive_self_reads(cls_name, attr, ic.module_deps)
                    {
                        if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                        {
                            ic.expr_error(expr, "TY204", format!("Property '{self_name}.{attr}' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
                return;
            }
            chk(value, ic);
        }
        ExprKind::Call { func, args, keywords } =>
        {
            if let ExprKind::Attribute { value, attr } = &func.kind
            {
                if matches!(&value.kind, ExprKind::Name(n) if n == self_name)
                {
                    for f in resolve_transitive_self_reads(cls_name, attr, ic.module_deps)
                    {
                        if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                        {
                            ic.expr_error(expr, "TY204", format!("Method '{self_name}.{attr}()' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
            }
            else if let ExprKind::Lambda { body, .. } = &func.kind { chk(body, ic); }
            else if let ExprKind::Name(fn_n) = &func.kind
            {
                if args.first().is_some_and(|a| matches!(&a.kind, ExprKind::Name(n) if n == self_name))
                {
                    for d in builtin_self_dunders(fn_n)
                    {
                        for f in resolve_transitive_self_reads(cls_name, d, ic.module_deps)
                        {
                            if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                            {
                                ic.expr_error(expr, "TY204", format!("'{fn_n}({self_name})' reads field '{self_name}.{f}' before initialization in '__init__'"));
                            }
                        }
                    }
                }
                if let Some(rs) = nested.get(fn_n)
                {
                    for f in rs
                    {
                        if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                        {
                            ic.expr_error(expr, "TY204", format!("Function '{fn_n}()' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
            }
            chk(func, ic);
            for a in args { chk(a, ic); }
            for (_, v) in keywords { chk(v, ic); }
        }
        ExprKind::Binary { left, right, .. } => { chk(left, ic); chk(right, ic); }
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Yield(Some(operand))
        | ExprKind::YieldFrom(operand) | ExprKind::Starred(operand)
        | ExprKind::NamedExpr { value: operand, .. } => chk(operand, ic),
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => for v in values { chk(v, ic); },
        ExprKind::Dict(entries) => for (k, v) in entries { if let Some(ke) = k { chk(ke, ic); } chk(v, ic); },
        ExprKind::Compare { left, comparators, .. } => { chk(left, ic); for c in comparators { chk(c, ic); } }
        ExprKind::IfExp { test, body, orelse } => { chk(test, ic); chk(body, ic); chk(orelse, ic); }
        ExprKind::Subscript { value, slice } =>
        {
            chk(value, ic);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => chk(i, ic),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { chk(p, ic); },
            }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: e, .. } = p { chk(e, ic); } },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            chk(elt, ic);
            for g in generators { chk(&g.iter, ic); for cond in &g.ifs { chk(cond, ic); } }
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            chk(key, ic); chk(value, ic);
            for g in generators { chk(&g.iter, ic); for cond in &g.ifs { chk(cond, ic); } }
        }
        _ => {}
    }
}
