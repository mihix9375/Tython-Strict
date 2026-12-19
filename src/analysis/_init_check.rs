//! Strict `__init__` field initialization checking (`#65`, `#76`, `#99`, `#143`, `#147`, `#153`, `#154`, `#155`, `#157`) and dataclass MRO collection.

use std::collections::{HashMap, HashSet};

use crate::analysis::_init_loops::{collect_self_assigned, merge_opt_set};
pub(crate) use crate::analysis::_init_loops::collect_dataclass_info;
use crate::analysis::_init_read::check_read_in_stmt;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::narrowing::contains_break;
use crate::analysis::type_subst::collect_concrete_base_bundle;
use crate::syntax::ast::{Expr, ExprKind, NodeId, PatternKind, Stmt, StmtKind};
use crate::types::typesys::{ClassType, TType};

/// Enforce required non-default fields initialized on all paths & not read early (`#143`–`#157`, `#185`, `#194`–`#196`).
pub(crate) fn check_class_init(stmt: &Stmt, cls: &ClassType, has_dc: bool, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { methods, decorators, .. } = &stmt.kind else { return; };
    let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name, .. } if name == "__init__"));
    let dc_init_false = crate::analysis::_dataclass::has_dc_flag_false(decorators, &ctx.dc_aliases, "init");
    if has_dc && !dc_init_false && !has_init { crate::analysis::_init_loops::check_dc_post_init(stmt, cls, ctx); return; }
    let base_bundle = collect_concrete_base_bundle(cls, &ctx.type_env);
    let req_own: Vec<&str> = cls.attrs.iter().filter(|f| f.required && !f.has_default).map(|f| f.name.as_str()).collect();
    let base_req: Vec<&str> = base_bundle.attrs.values().filter(|f| f.required && !f.has_default).map(|f| f.name.as_str()).collect();
    let mut req_read: Vec<&str> = req_own.clone();
    for br in &base_req { if !req_read.contains(br) { req_read.push(br); } }
    let init_stmt = methods.iter().find(|m| matches!(&m.kind, StmtKind::FuncDef { name, .. } if name == "__init__"));
    let Some(init_fn) = init_stmt else
    {
        let base_has_init = base_bundle.methods.contains_key("__init__");
        let missing: Vec<&str> = req_own.into_iter().filter(|f| !(base_has_init && base_bundle.attrs.contains_key(*f))).collect();
        if !missing.is_empty()
        {
            ctx.span_error(stmt.span, "TY204", format!("Class '{}' has uninitialized field(s) ({}) without '__init__'", cls.name, missing.join(", ")));
        }
        return;
    };
    let StmtKind::FuncDef { params, body, .. } = &init_fn.kind else { return; };
    let self_name = params.first().map_or("self", |p| p.name.as_str());
    let (exh, etypes) = (ctx.exhausted_matches.clone(), ctx.expr_types.clone());
    let mut nested = HashMap::new();
    let state = analyze_block(body, self_name, &cls.name, &HashSet::new(), false, &req_read, &base_req, &exh, &etypes, &mut nested, ctx);
    let final_set = match (state.reaches_end, state.early_ret)
    {
        (true, Some(er)) => state.assigned.intersection(&er).cloned().collect(),
        (true, None) => state.assigned,
        (false, Some(er)) => er,
        (false, None) => return,
    };
    for f in &req_own { if state.super_called && base_bundle.attrs.contains_key(*f) { continue; } if !final_set.contains(*f) { ctx.span_error(init_fn.span, "TY204", format!("Class '{}' '__init__' does not initialize field '{f}' on all paths", cls.name)); } }
    if !state.super_called { for f in &base_req { if !final_set.contains(*f) { ctx.span_error(init_fn.span, "TY204", format!("Class '{}' '__init__' does not initialize inherited field '{f}'", cls.name)); } } }
}

pub(super) struct InitState { pub assigned: HashSet<String>, pub early_ret: Option<HashSet<String>>, pub break_assigned: Option<HashSet<String>>, pub super_called: bool, pub reaches_end: bool }

#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_block(
    stmts: &[Stmt], self_name: &str, cls_name: &str, init_assigned: &HashSet<String>, init_super: bool,
    req_read: &[&str], base_req: &[&str], exh: &HashSet<NodeId>, etypes: &HashMap<NodeId, TType>,
    nested: &mut HashMap<String, HashSet<String>>, ctx: &mut CheckContext,
) -> InitState
{
    let mut st = InitState { assigned: init_assigned.clone(), early_ret: None, break_assigned: None, super_called: init_super, reaches_end: true };
    for stmt in stmts
    {
        if !st.reaches_end { break; }
        if let StmtKind::FuncDef { name: fn_n, body: fn_b, .. } = &stmt.kind
        {
            let (mut rs, mut cs) = (HashSet::new(), HashSet::new());
            crate::analysis::_init_methods::collect_stmt_self_refs(fn_b, self_name, &mut rs, &mut cs);
            for cm in cs { rs.extend(crate::analysis::_init_methods::resolve_transitive_self_reads(cls_name, &cm, &ctx.module_deps)); }
            nested.insert(fn_n.clone(), rs);
            continue;
        }
        check_read_in_stmt(stmt, self_name, cls_name, &st.assigned, req_read, nested, ctx);
        match &stmt.kind
        {
            StmtKind::Assign { target, op: None, .. } => collect_self_assigned(target, self_name, &mut st.assigned),
            StmtKind::AssignChain { targets, .. } => for t in targets { collect_self_assigned(t, self_name, &mut st.assigned); },
            StmtKind::ExprStmt(e) =>
            {
                if is_super_init(e) { st.super_called = true; for br in base_req { st.assigned.insert((*br).to_string()); } }
                if matches!(etypes.get(&e.id), Some(TType::Never)) { st.reaches_end = false; }
            }
            StmtKind::Return { .. } => { st.early_ret = merge_opt_set(st.early_ret, Some(st.assigned.clone())); st.reaches_end = false; }
            StmtKind::Break => { st.break_assigned = merge_opt_set(st.break_assigned, Some(st.assigned.clone())); st.reaches_end = false; }
            StmtKind::Raise { .. } | StmtKind::Continue => { st.reaches_end = false; }
            StmtKind::If { body, orelse, .. } =>
            {
                let tb = analyze_block(body, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                let eb = analyze_block(orelse, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                let m = merge_two(tb, eb);
                st.assigned = m.assigned; st.early_ret = merge_opt_set(st.early_ret, m.early_ret);
                st.break_assigned = merge_opt_set(st.break_assigned, m.break_assigned);
                st.super_called = m.super_called; st.reaches_end = m.reaches_end;
            }
            StmtKind::For { body, orelse, .. } =>
            {
                let bb = analyze_block(body, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                st.early_ret = merge_opt_set(st.early_ret, bb.early_ret);
                if !orelse.is_empty()
                {
                    let ob = analyze_block(orelse, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                    st.early_ret = merge_opt_set(st.early_ret, ob.early_ret);
                    if !contains_break(body)
                    {
                        if ob.reaches_end { st.assigned = ob.assigned; st.super_called |= ob.super_called; }
                        else { st.reaches_end = false; }
                    }
                    else if ob.reaches_end
                    {
                        if let Some(ba) = bb.break_assigned { st.assigned = ba.intersection(&ob.assigned).cloned().collect(); }
                    }
                }
            }
            StmtKind::While { test, body, orelse } =>
            {
                let bb = analyze_block(body, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                st.early_ret = merge_opt_set(st.early_ret, bb.early_ret);
                if matches!(test.kind, ExprKind::Bool(true))
                {
                    if let Some(ba) = bb.break_assigned { st.assigned = ba; st.reaches_end = true; }
                    else { st.reaches_end = false; }
                }
                else if !orelse.is_empty()
                {
                    let ob = analyze_block(orelse, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                    st.early_ret = merge_opt_set(st.early_ret, ob.early_ret);
                    if !contains_break(body) && ob.reaches_end { st.assigned = ob.assigned; st.super_called |= ob.super_called; }
                }
            }
            StmtKind::Match { cases, .. } =>
            {
                let has_catch = cases.iter().any(|c| c.guard.is_none() && matches!(&c.pattern.kind, PatternKind::MatchAs { pattern: None, .. }));
                let is_exh = exh.contains(&stmt.id) || has_catch;
                let bs: Vec<InitState> = cases.iter().map(|c| analyze_block(&c.body, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx)).collect();
                let reaches = !is_exh || bs.iter().any(|b| b.reaches_end);
                for b in &bs { st.early_ret = merge_opt_set(st.early_ret, b.early_ret.clone()); st.break_assigned = merge_opt_set(st.break_assigned, b.break_assigned.clone()); }
                if is_exh
                {
                    let (mut norm, mut sup_all) = (None, true);
                    for b in bs { if b.reaches_end { norm = merge_opt_set(norm, Some(b.assigned)); sup_all &= b.super_called; } }
                    if let Some(n) = norm { st.assigned = n; st.super_called = sup_all; }
                }
                st.reaches_end = reaches;
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                let (pre_a, pre_s) = (st.assigned.clone(), st.super_called);
                let tb = analyze_block(body, self_name, cls_name, &pre_a, pre_s, req_read, base_req, exh, etypes, nested, ctx);
                let ob = if orelse.is_empty() { tb } else if tb.reaches_end
                {
                    let mut o = analyze_block(orelse, self_name, cls_name, &tb.assigned, tb.super_called, req_read, base_req, exh, etypes, nested, ctx);
                    o.early_ret = merge_opt_set(tb.early_ret, o.early_ret); o.break_assigned = merge_opt_set(tb.break_assigned, o.break_assigned); o
                }
                else { InitState { assigned: HashSet::new(), early_ret: tb.early_ret, break_assigned: tb.break_assigned, super_called: false, reaches_end: false } };
                let mut acc = ob;
                for h in handlers { acc = merge_two(acc, analyze_block(&h.body, self_name, cls_name, &pre_a, pre_s, req_read, base_req, exh, etypes, nested, ctx)); }
                let fb_own = if finalbody.is_empty() { HashSet::new() }
                else { analyze_block(finalbody, self_name, cls_name, &HashSet::new(), false, &[], base_req, exh, etypes, &mut nested.clone(), ctx).assigned };
                let fb = analyze_block(finalbody, self_name, cls_name, &acc.assigned, acc.super_called, req_read, base_req, exh, etypes, nested, ctx);
                st.early_ret = merge_opt_set(st.early_ret, acc.early_ret).map(|er| er.union(&fb_own).cloned().collect());
                st.break_assigned = merge_opt_set(st.break_assigned, acc.break_assigned);
                st.assigned = fb.assigned; st.super_called = fb.super_called; st.reaches_end = acc.reaches_end && fb.reaches_end;
            }
            StmtKind::With { body, .. } =>
            {
                let wb = analyze_block(body, self_name, cls_name, &st.assigned, st.super_called, req_read, base_req, exh, etypes, nested, ctx);
                st.assigned = wb.assigned; st.early_ret = merge_opt_set(st.early_ret, wb.early_ret);
                st.break_assigned = merge_opt_set(st.break_assigned, wb.break_assigned);
                st.super_called = wb.super_called; st.reaches_end = wb.reaches_end;
            }
            _ => {}
        }
    }
    st
}

fn merge_two(a: InitState, b: InitState) -> InitState
{
    let (early_ret, break_assigned) = (merge_opt_set(a.early_ret, b.early_ret), merge_opt_set(a.break_assigned, b.break_assigned));
    let (assigned, super_called) = match (a.reaches_end, b.reaches_end)
    {
        (true, true) => (a.assigned.intersection(&b.assigned).cloned().collect(), a.super_called && b.super_called),
        (true, false) => (a.assigned, a.super_called),
        (false, true) => (b.assigned, b.super_called),
        (false, false) => (HashSet::new(), false),
    };
    InitState { assigned, early_ret, break_assigned, super_called, reaches_end: a.reaches_end || b.reaches_end }
}

fn is_super_init(e: &Expr) -> bool
{
    let ExprKind::Call { func, .. } = &e.kind else { return false; };
    let ExprKind::Attribute { value, attr } = &func.kind else { return false; };
    if attr != "__init__" { return false; }
    let ExprKind::Call { func: sup, .. } = &value.kind else { return false; };
    matches!(&sup.kind, ExprKind::Name(n) if n == "super")
}
