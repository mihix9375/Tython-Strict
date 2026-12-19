//! Statement and expression reference collection for `_order_check` (`#135`, `#145`).

use std::collections::HashSet;

use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};

/// Collect top-level names referenced inside `stmts` (ignoring `locals`).
pub(super) fn collect_block_refs(
    stmts: &[Stmt], locals: &HashSet<String>, top: &HashSet<String>, cls_ctx: Option<&str>, out: &mut HashSet<String>,
)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { value: Some(v), .. } | StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } =>
                collect_expr_refs(v, locals, top, cls_ctx, out),
            StmtKind::Assign { target, value, op } =>
            {
                if op.is_some() { collect_expr_refs(target, locals, top, cls_ctx, out); }
                collect_expr_refs(value, locals, top, cls_ctx, out);
            }
            StmtKind::AssignChain { targets, value } =>
            {
                for t in targets { collect_expr_refs(t, locals, top, cls_ctx, out); }
                collect_expr_refs(value, locals, top, cls_ctx, out);
            }
            StmtKind::Assert { test, msg } =>
            {
                collect_expr_refs(test, locals, top, cls_ctx, out);
                if let Some(m) = msg { collect_expr_refs(m, locals, top, cls_ctx, out); }
            }
            StmtKind::Raise { exc, cause } =>
            {
                if let Some(e) = exc { collect_expr_refs(e, locals, top, cls_ctx, out); }
                if let Some(c) = cause { collect_expr_refs(c, locals, top, cls_ctx, out); }
            }
            StmtKind::Del { targets } => for t in targets { collect_expr_refs(t, locals, top, cls_ctx, out); },
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let mut l2 = locals.clone();
                l2.insert(name.clone());
                for p in params { l2.insert(p.name.clone()); if let Some(d) = &p.default { collect_expr_refs(d, locals, top, cls_ctx, out); } }
                l2.extend(collect_fn_local_decls(body));
                collect_block_refs(body, &l2, top, cls_ctx, out);
            }
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
            {
                collect_expr_refs(test, locals, top, cls_ctx, out);
                collect_block_refs(body, locals, top, cls_ctx, out);
                collect_block_refs(orelse, locals, top, cls_ctx, out);
            }
            StmtKind::For { iter_expr, body, orelse, .. } =>
            {
                collect_expr_refs(iter_expr, locals, top, cls_ctx, out);
                collect_block_refs(body, locals, top, cls_ctx, out);
                collect_block_refs(orelse, locals, top, cls_ctx, out);
            }
            StmtKind::With { items, body, .. } =>
            {
                for it in items { collect_expr_refs(&it.context, locals, top, cls_ctx, out); }
                collect_block_refs(body, locals, top, cls_ctx, out);
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                collect_block_refs(body, locals, top, cls_ctx, out);
                for h in handlers { collect_block_refs(&h.body, locals, top, cls_ctx, out); }
                collect_block_refs(orelse, locals, top, cls_ctx, out);
                collect_block_refs(finalbody, locals, top, cls_ctx, out);
            }
            StmtKind::Match { subject, cases } =>
            {
                collect_expr_refs(subject, locals, top, cls_ctx, out);
                for c in cases
                {
                    if let Some(g) = &c.guard { collect_expr_refs(g, locals, top, cls_ctx, out); }
                    collect_block_refs(&c.body, locals, top, cls_ctx, out);
                }
            }
            _ => {}
        }
    }
}

fn bind_pat_names(e: &Expr, out: &mut HashSet<String>)
{
    match &e.kind
    {
        ExprKind::Name(n) => { out.insert(n.clone()); }
        ExprKind::Tuple(vs) | ExprKind::List(vs) => for v in vs { bind_pat_names(v, out); },
        ExprKind::Starred(i) => bind_pat_names(i, out),
        _ => {}
    }
}

fn collect_expr_refs(e: &Expr, locals: &HashSet<String>, top: &HashSet<String>, cls_ctx: Option<&str>, out: &mut HashSet<String>)
{
    match &e.kind
    {
        ExprKind::Name(n) => if !locals.contains(n) && top.contains(n) { out.insert(n.clone()); },
        ExprKind::Attribute { value, attr } =>
        {
            if let (Some(cn), ExprKind::Name(rn)) = (cls_ctx, &value.kind)
            {
                if rn == "self" { out.insert(format!("{cn}.{attr}")); }
            }
            collect_expr_refs(value, locals, top, cls_ctx, out);
        }
        ExprKind::Unary { operand: value, .. } | ExprKind::Await(value)
        | ExprKind::Starred(value) | ExprKind::NamedExpr { value, .. } => collect_expr_refs(value, locals, top, cls_ctx, out),
        ExprKind::Binary { left, right, .. } => { collect_expr_refs(left, locals, top, cls_ctx, out); collect_expr_refs(right, locals, top, cls_ctx, out); }
        ExprKind::Call { func, args, keywords } =>
        {
            collect_expr_refs(func, locals, top, cls_ctx, out);
            for a in args { collect_expr_refs(a, locals, top, cls_ctx, out); }
            for (_, v) in keywords { collect_expr_refs(v, locals, top, cls_ctx, out); }
        }
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { collect_expr_refs(v, locals, top, cls_ctx, out); },
        ExprKind::Dict(entries) => for (k, v) in entries
        {
            if let Some(ke) = k { collect_expr_refs(ke, locals, top, cls_ctx, out); }
            collect_expr_refs(v, locals, top, cls_ctx, out);
        },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            let mut l2 = locals.clone();
            for g in generators
            {
                collect_expr_refs(&g.iter, &l2, top, cls_ctx, out);
                bind_pat_names(&g.target, &mut l2);
                for cond in &g.ifs { collect_expr_refs(cond, &l2, top, cls_ctx, out); }
            }
            collect_expr_refs(elt, &l2, top, cls_ctx, out);
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            let mut l2 = locals.clone();
            for g in generators
            {
                collect_expr_refs(&g.iter, &l2, top, cls_ctx, out);
                bind_pat_names(&g.target, &mut l2);
                for cond in &g.ifs { collect_expr_refs(cond, &l2, top, cls_ctx, out); }
            }
            collect_expr_refs(key, &l2, top, cls_ctx, out);
            collect_expr_refs(value, &l2, top, cls_ctx, out);
        }
        ExprKind::Compare { left, comparators, .. } => { collect_expr_refs(left, locals, top, cls_ctx, out); for c in comparators { collect_expr_refs(c, locals, top, cls_ctx, out); } }
        ExprKind::IfExp { test, body, orelse } => { collect_expr_refs(test, locals, top, cls_ctx, out); collect_expr_refs(body, locals, top, cls_ctx, out); collect_expr_refs(orelse, locals, top, cls_ctx, out); }
        ExprKind::Subscript { value, slice } =>
        {
            collect_expr_refs(value, locals, top, cls_ctx, out);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => collect_expr_refs(i, locals, top, cls_ctx, out),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { collect_expr_refs(p, locals, top, cls_ctx, out); },
            }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: x, .. } = p { collect_expr_refs(x, locals, top, cls_ctx, out); } },
        ExprKind::Lambda { body, params } =>
        {
            let mut l2 = locals.clone();
            for p in params { l2.insert(p.name.clone()); if let Some(d) = &p.default { collect_expr_refs(d, locals, top, cls_ctx, out); } }
            collect_expr_refs(body, &l2, top, cls_ctx, out);
        }
        _ => {}
    }
}
