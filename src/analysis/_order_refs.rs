//! Statement and expression reference collection for `_order_check` (`#135`, `#145`).

use std::collections::{HashMap, HashSet};

use crate::analysis::_dunder_deps::{record_aug_dunder_refs, record_cm_hooks, record_expr_dunder_refs, record_iter_hooks, record_truthy_hooks};
use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, ParamNode, Stmt, StmtKind, SubscriptSlice, TypeNode};

pub(super) struct RefEnv<'a>
{
    pub top: &'a HashSet<String>,
    pub cls_ctx: Option<&'a str>,
    pub class_bases: &'a HashMap<String, Vec<String>>,
    pub param_classes: HashMap<String, String>,
}

pub(super) fn build_param_classes(params: &[ParamNode]) -> HashMap<String, String>
{
    let mut out = HashMap::new();
    for p in params
    {
        if let Some(TypeNode::Named { name, .. }) = &p.type_ann { out.insert(p.name.clone(), name.clone()); }
    }
    out
}

fn ctor_class_name<'a>(e: &'a Expr, top: &HashSet<String>) -> Option<&'a str>
{
    if let ExprKind::Call { func, .. } = &e.kind { if let ExprKind::Name(cn) = &func.kind { if top.contains(cn) { return Some(cn.as_str()); } } }
    None
}
/// Collect top-level names and method references inside `stmts` (ignoring `locals`).
pub(super) fn collect_block_refs(stmts: &[Stmt], locals: &HashSet<String>, env: &RefEnv<'_>, out: &mut HashSet<String>) { collect_block_refs_mut(stmts, locals, env, &mut env.param_classes.clone(), out); }

fn collect_block_refs_mut(stmts: &[Stmt], locals: &HashSet<String>, env: &RefEnv<'_>, vc: &mut HashMap<String, String>, out: &mut HashSet<String>)
{
    for s in stmts
    {
        let cur_env = RefEnv { top: env.top, cls_ctx: env.cls_ctx, class_bases: env.class_bases, param_classes: vc.clone() };
        match &s.kind
        {
            StmtKind::VarDecl { name, type_ann, value, .. } =>
            {
                if let Some(v) = value { collect_expr_refs(v, locals, &cur_env, out); }
                if let Some(TypeNode::Named { name: tn, .. }) = type_ann { vc.insert(name.clone(), tn.clone()); }
                else if let Some(cn) = value.as_ref().and_then(|v| ctor_class_name(v, env.top)) { vc.insert(name.clone(), cn.to_string()); }
            }
            StmtKind::ExprStmt(v) | StmtKind::Return { value: Some(v) } => collect_expr_refs(v, locals, &cur_env, out),
            StmtKind::Assign { target, value, op } =>
            {
                if let Some(op_s) = op { collect_expr_refs(target, locals, &cur_env, out); record_aug_dunder_refs(target, op_s, env.top, env.cls_ctx, vc, out); }
                collect_expr_refs(value, locals, &cur_env, out);
                if let ExprKind::Name(n) = &target.kind { if let Some(cn) = ctor_class_name(value, env.top) { vc.insert(n.clone(), cn.to_string()); } }
            }
            StmtKind::AssignChain { targets, value } => { for t in targets { collect_expr_refs(t, locals, &cur_env, out); } collect_expr_refs(value, locals, &cur_env, out); }
            StmtKind::Assert { test, msg } => { record_truthy_hooks(test, env.top, env.cls_ctx, vc, out); collect_expr_refs(test, locals, &cur_env, out); if let Some(m) = msg { collect_expr_refs(m, locals, &cur_env, out); } }
            StmtKind::Raise { exc, cause } => { if let Some(e) = exc { collect_expr_refs(e, locals, &cur_env, out); } if let Some(c) = cause { collect_expr_refs(c, locals, &cur_env, out); } }
            StmtKind::Del { targets } => for t in targets { collect_expr_refs(t, locals, &cur_env, out); },
            StmtKind::FuncDef { name, params, body, .. } =>
            {
                let mut l2 = locals.clone(); l2.insert(name.clone());
                let mut pc2 = vc.clone();
                for p in params
                {
                    l2.insert(p.name.clone()); pc2.remove(&p.name);
                    if let Some(TypeNode::Named { name: tn, .. }) = &p.type_ann { pc2.insert(p.name.clone(), tn.clone()); }
                    if let Some(d) = &p.default { collect_expr_refs(d, locals, &cur_env, out); }
                }
                l2.extend(collect_fn_local_decls(body));
                collect_block_refs_mut(body, &l2, env, &mut pc2, out);
            }
            StmtKind::ClassDef { body, methods, .. } =>
            {
                collect_block_refs_mut(body, locals, env, &mut vc.clone(), out);
                for m in methods { if let StmtKind::FuncDef { .. } = &m.kind { collect_block_refs_mut(std::slice::from_ref(m), locals, env, &mut vc.clone(), out); } }
            }
            StmtKind::If { test, body, orelse } | StmtKind::While { test, body, orelse } =>
                { record_truthy_hooks(test, env.top, env.cls_ctx, vc, out); collect_expr_refs(test, locals, &cur_env, out); collect_block_refs_mut(body, locals, env, &mut vc.clone(), out); collect_block_refs_mut(orelse, locals, env, &mut vc.clone(), out); }
            StmtKind::For { target, iter_expr, body, orelse, is_async } =>
            {
                record_iter_hooks(iter_expr, *is_async, env.top, env.cls_ctx, vc, out);
                collect_expr_refs(iter_expr, locals, &cur_env, out);
                let mut b_vc = vc.clone();
                if let (ExprKind::Name(tn), ExprKind::List(vs) | ExprKind::Tuple(vs) | ExprKind::Set(vs)) = (&target.kind, &iter_expr.kind)
                {
                    if let Some(cn) = vs.iter().find_map(|v| ctor_class_name(v, env.top)) { b_vc.insert(tn.clone(), cn.to_string()); }
                }
                collect_block_refs_mut(body, locals, env, &mut b_vc, out);
                collect_block_refs_mut(orelse, locals, env, &mut vc.clone(), out);
            }
            StmtKind::With { items, body, is_async } => { for it in items { record_cm_hooks(&it.context, *is_async, env.top, env.cls_ctx, vc, out); collect_expr_refs(&it.context, locals, &cur_env, out); } collect_block_refs_mut(body, locals, env, &mut vc.clone(), out); }
            StmtKind::Try { body, handlers, orelse, finalbody } => { collect_block_refs_mut(body, locals, env, &mut vc.clone(), out); for h in handlers { collect_block_refs_mut(&h.body, locals, env, &mut vc.clone(), out); } collect_block_refs_mut(orelse, locals, env, &mut vc.clone(), out); collect_block_refs_mut(finalbody, locals, env, &mut vc.clone(), out); }
            StmtKind::Match { subject, cases } => { collect_expr_refs(subject, locals, &cur_env, out); for c in cases { if let Some(g) = &c.guard { collect_expr_refs(g, locals, &cur_env, out); } collect_block_refs_mut(&c.body, locals, env, &mut vc.clone(), out); } }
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

fn is_super_call(e: &Expr) -> bool
{
    matches!(&e.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if n == "super"))
}

fn collect_expr_refs(e: &Expr, locals: &HashSet<String>, env: &RefEnv<'_>, out: &mut HashSet<String>)
{
    record_expr_dunder_refs(e, locals, env.top, env.cls_ctx, &env.param_classes, out);
    match &e.kind
    {
        ExprKind::Name(n) => if !locals.contains(n) && env.top.contains(n) { out.insert(n.clone()); },
        ExprKind::Attribute { value, attr } =>
        {
            if let (Some(cn), ExprKind::Name(rn)) = (env.cls_ctx, &value.kind)
            {
                if rn == "self" { out.insert(format!("{cn}.{attr}")); }
            }
            if let (Some(cn), true) = (env.cls_ctx, is_super_call(value))
            {
                if let Some(bases) = env.class_bases.get(cn) { for b in bases { out.insert(format!("{b}.{attr}")); } }
            }
            if let ExprKind::Name(pn) = &value.kind
            {
                if let Some(cls_n) = env.param_classes.get(pn) { if env.top.contains(cls_n) { out.insert(format!("{cls_n}.{attr}")); } }
            }
            if let Some(cn) = ctor_class_name(value, env.top) { out.insert(format!("{cn}.{attr}")); }
            collect_expr_refs(value, locals, env, out);
        }
        ExprKind::Unary { operand: value, .. } | ExprKind::Await(value)
        | ExprKind::Starred(value) | ExprKind::NamedExpr { value, .. } => collect_expr_refs(value, locals, env, out),
        ExprKind::Binary { left, right, .. } => { collect_expr_refs(left, locals, env, out); collect_expr_refs(right, locals, env, out); }
        ExprKind::Call { func, args, keywords } =>
        {
            collect_expr_refs(func, locals, env, out);
            for a in args { collect_expr_refs(a, locals, env, out); }
            for (_, v) in keywords { collect_expr_refs(v, locals, env, out); }
        }
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) =>
            for v in values { collect_expr_refs(v, locals, env, out); },
        ExprKind::Dict(entries) => for (k, v) in entries
        {
            if let Some(ke) = k { collect_expr_refs(ke, locals, env, out); }
            collect_expr_refs(v, locals, env, out);
        },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            let mut l2 = locals.clone();
            for g in generators
            {
                collect_expr_refs(&g.iter, &l2, env, out);
                bind_pat_names(&g.target, &mut l2);
                for cond in &g.ifs { collect_expr_refs(cond, &l2, env, out); }
            }
            collect_expr_refs(elt, &l2, env, out);
        }
        ExprKind::DictComp { key, value, generators } =>
        {
            let mut l2 = locals.clone();
            for g in generators
            {
                collect_expr_refs(&g.iter, &l2, env, out);
                bind_pat_names(&g.target, &mut l2);
                for cond in &g.ifs { collect_expr_refs(cond, &l2, env, out); }
            }
            collect_expr_refs(key, &l2, env, out);
            collect_expr_refs(value, &l2, env, out);
        }
        ExprKind::Compare { left, comparators, .. } => { collect_expr_refs(left, locals, env, out); for c in comparators { collect_expr_refs(c, locals, env, out); } }
        ExprKind::IfExp { test, body, orelse } => { collect_expr_refs(test, locals, env, out); collect_expr_refs(body, locals, env, out); collect_expr_refs(orelse, locals, env, out); }
        ExprKind::Subscript { value, slice } =>
        {
            collect_expr_refs(value, locals, env, out);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => collect_expr_refs(i, locals, env, out),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { collect_expr_refs(p, locals, env, out); },
            }
        }
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: x, .. } = p { collect_expr_refs(x, locals, env, out); } },
        ExprKind::Lambda { body, params } =>
        {
            let mut l2 = locals.clone();
            for p in params { l2.insert(p.name.clone()); if let Some(d) = &p.default { collect_expr_refs(d, locals, env, out); } }
            collect_expr_refs(body, &l2, env, out);
        }
        _ => {}
    }
}
