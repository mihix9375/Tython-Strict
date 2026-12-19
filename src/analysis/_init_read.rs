//! Detects reads of uninitialized required instance fields inside `__init__` (`#76`).

use std::collections::{HashMap, HashSet};

use crate::analysis::_init_methods::resolve_transitive_self_reads;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};

pub(crate) fn check_read_in_stmt(
    stmt: &Stmt, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ctx: &mut CheckContext,
)
{
    let chk = |e: &Expr, c: &mut CheckContext| check_expr_reads(e, self_name, cls_name, assigned, req_own, nested, c);
    match &stmt.kind
    {
        StmtKind::Assign { target, value, op } =>
        {
            if op.is_some() { chk(target, ctx); }
            else { check_target_base_reads(target, self_name, cls_name, assigned, req_own, nested, ctx); }
            chk(value, ctx);
        }
        StmtKind::AssignChain { targets, value } =>
        {
            for t in targets { check_target_base_reads(t, self_name, cls_name, assigned, req_own, nested, ctx); }
            chk(value, ctx);
        }
        StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => chk(v, ctx),
        StmtKind::Raise { exc, cause } =>
        {
            if let Some(e) = exc { chk(e, ctx); }
            if let Some(c) = cause { chk(c, ctx); }
        }
        StmtKind::Assert { test, msg } => { chk(test, ctx); if let Some(m) = msg { chk(m, ctx); } }
        StmtKind::If { test, .. } | StmtKind::While { test, .. } => chk(test, ctx),
        StmtKind::For { iter_expr, .. } => chk(iter_expr, ctx),
        StmtKind::Match { subject, .. } => chk(subject, ctx),
        StmtKind::With { items, .. } => for it in items { chk(&it.context, ctx); },
        StmtKind::Del { targets } => for t in targets { check_target_base_reads(t, self_name, cls_name, assigned, req_own, nested, ctx); },
        _ => {}
    }
}

fn check_target_base_reads(
    target: &Expr, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ctx: &mut CheckContext,
)
{
    match &target.kind
    {
        ExprKind::Attribute { value, .. } => if !matches!(&value.kind, ExprKind::Name(n) if n == self_name) { check_expr_reads(value, self_name, cls_name, assigned, req_own, nested, ctx); },
        ExprKind::Subscript { value, slice } =>
        {
            check_expr_reads(value, self_name, cls_name, assigned, req_own, nested, ctx);
            if let SubscriptSlice::Index(idx) = slice.as_ref() { check_expr_reads(idx, self_name, cls_name, assigned, req_own, nested, ctx); }
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) => for e in elts { check_target_base_reads(e, self_name, cls_name, assigned, req_own, nested, ctx); },
        ExprKind::Starred(inner) => check_target_base_reads(inner, self_name, cls_name, assigned, req_own, nested, ctx),
        _ => {}
    }
}

pub(crate) fn check_expr_reads(
    expr: &Expr, self_name: &str, cls_name: &str, assigned: &HashSet<String>, req_own: &[&str],
    nested: &HashMap<String, HashSet<String>>, ctx: &mut CheckContext,
)
{
    let chk = |e: &Expr, c: &mut CheckContext| check_expr_reads(e, self_name, cls_name, assigned, req_own, nested, c);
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
                else
                {
                    for f in resolve_transitive_self_reads(cls_name, attr, &ctx.module_deps)
                    {
                        if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                        {
                            ctx.expr_error(expr, "TY204", format!("Property '{self_name}.{attr}' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
                return;
            }
            chk(value, ctx);
        }
        ExprKind::Call { func, args, keywords } =>
        {
            if let ExprKind::Attribute { value, attr } = &func.kind
            {
                if matches!(&value.kind, ExprKind::Name(n) if n == self_name)
                {
                    for f in resolve_transitive_self_reads(cls_name, attr, &ctx.module_deps)
                    {
                        if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                        {
                            ctx.expr_error(expr, "TY204", format!("Method '{self_name}.{attr}()' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
            }
            else if let ExprKind::Lambda { body, .. } = &func.kind { chk(body, ctx); }
            else if let ExprKind::Name(fn_n) = &func.kind
            {
                if args.first().is_some_and(|a| matches!(&a.kind, ExprKind::Name(n) if n == self_name))
                {
                    for d in crate::analysis::_init_methods::builtin_self_dunders(fn_n)
                    {
                        for f in resolve_transitive_self_reads(cls_name, d, &ctx.module_deps)
                        {
                            if req_own.contains(&f.as_str()) && !assigned.contains(f.as_str())
                            {
                                ctx.expr_error(expr, "TY204", format!("'{fn_n}({self_name})' reads field '{self_name}.{f}' before initialization in '__init__'"));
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
                            ctx.expr_error(expr, "TY204", format!("Function '{fn_n}()' reads field '{self_name}.{f}' before initialization in '__init__'"));
                        }
                    }
                }
            }
            chk(func, ctx);
            for a in args { chk(a, ctx); }
            for (_, v) in keywords { chk(v, ctx); }
        }
        ExprKind::Binary { left, right, .. } => { chk(left, ctx); chk(right, ctx); }
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand)
        | ExprKind::NamedExpr { value: operand, .. } => chk(operand, ctx),
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => for v in values { chk(v, ctx); },
        ExprKind::Dict(entries) => for (k, v) in entries { if let Some(ke) = k { chk(ke, ctx); } chk(v, ctx); },
        ExprKind::Compare { left, comparators, .. } => { chk(left, ctx); for c in comparators { chk(c, ctx); } }
        ExprKind::IfExp { test, body, orelse } => { chk(test, ctx); chk(body, ctx); chk(orelse, ctx); }
        ExprKind::Subscript { value, slice } =>
        {
            chk(value, ctx);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => chk(i, ctx),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { chk(p, ctx); },
            }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: e, .. } = p { chk(e, ctx); } },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            chk(elt, ctx);
            for g in generators { chk(&g.iter, ctx); for cond in &g.ifs { chk(cond, ctx); } }
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            chk(key, ctx); chk(value, ctx);
            for g in generators { chk(&g.iter, ctx); for cond in &g.ifs { chk(cond, ctx); } }
        }
        _ => {}
    }
}
