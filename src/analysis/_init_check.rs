//! Strict `__init__` field initialization checking (`#65`, `#76`, `#99`) and dataclass MRO collection.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::analysis::_init_read::check_read_in_stmt;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::type_subst::collect_concrete_base_bundle;
use crate::syntax::ast::{Expr, ExprKind, NodeId, PatternKind, Stmt, StmtKind};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FieldSpec, ParamType, TType};

fn collect_dc_rec(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>, fields: &mut Vec<FieldSpec>, frozen: &mut bool)
{
    let res = match ty { TType::TypeRef(_) => resolve_type(ty, env), _ => ty.clone() };
    let TType::Class(c) = res else { return; };
    if !seen.insert(c.name.clone()) { return; }
    if c.is_frozen { *frozen = true; }
    if !c.base_types.is_empty() { for bt in &c.base_types { collect_dc_rec(bt, env, seen, fields, frozen); } }
    else { for bn in &c.bases { collect_dc_rec(&TType::TypeRef(bn.clone()), env, seen, fields, frozen); } }
    for f in &c.attrs
    {
        if let Some(pos) = fields.iter().position(|x| x.name == f.name) { fields[pos] = f.clone(); }
        else { fields.push(f.clone()); }
    }
}

/// Collect inherited `@dataclass` constructor params in MRO order and inherited `is_frozen` (`#49`, `#50`).
pub(crate) fn collect_dataclass_info(cls: &ClassType, env: &TypeEnv) -> (Vec<ParamType>, bool)
{
    let (mut seen, mut fields, mut frozen) = (BTreeSet::new(), Vec::new(), cls.is_frozen);
    collect_dc_rec(&TType::Class(cls.clone()), env, &mut seen, &mut fields, &mut frozen);
    let params = fields.into_iter().map(|a| ParamType::new(a.name, a.ty, !a.required || a.has_default)).collect();
    (params, frozen)
}

/// Enforce `#33`/`#65`/`#76`/`#99`: required non-default fields initialized on all paths & not read early.
pub(crate) fn check_class_init(stmt: &Stmt, cls: &ClassType, has_dc: bool, ctx: &mut CheckContext)
{
    if has_dc { return; }
    let StmtKind::ClassDef { methods, .. } = &stmt.kind else { return; };
    let base_bundle = collect_concrete_base_bundle(cls, &ctx.type_env);
    let req_own: Vec<&str> = cls.attrs.iter().filter(|f| f.required && !f.has_default).map(|f| f.name.as_str()).collect();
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
    let exh = ctx.exhausted_matches.clone();
    let etypes = ctx.expr_types.clone();
    let state = analyze_block(body, self_name, &HashSet::new(), false, &req_own, &exh, &etypes, ctx);
    let final_set = match (state.reaches_end, state.early_ret)
    {
        (true, Some(er)) => state.assigned.intersection(&er).cloned().collect(),
        (true, None) => state.assigned,
        (false, Some(er)) => er,
        (false, None) => return,
    };
    for f in &req_own
    {
        if !final_set.contains(*f) { ctx.span_error(init_fn.span, "TY204", format!("Class '{}' '__init__' does not initialize field '{f}' on all paths", cls.name)); }
    }
    if !state.super_called
    {
        for f in base_bundle.attrs.values()
        {
            if f.required && !f.has_default && !final_set.contains(&f.name)
            {
                ctx.span_error(init_fn.span, "TY204", format!("Class '{}' '__init__' does not initialize inherited field '{}'", cls.name, f.name));
            }
        }
    }
}

struct InitState { assigned: HashSet<String>, early_ret: Option<HashSet<String>>, super_called: bool, reaches_end: bool }

fn merge_opt(a: Option<HashSet<String>>, b: Option<HashSet<String>>) -> Option<HashSet<String>>
{
    match (a, b) { (Some(x), Some(y)) => Some(x.intersection(&y).cloned().collect()), (Some(x), None) | (None, Some(x)) => Some(x), (None, None) => None }
}

#[allow(clippy::too_many_arguments)]
fn analyze_block(
    stmts: &[Stmt], self_name: &str, init_assigned: &HashSet<String>, init_super: bool,
    req_own: &[&str], exh: &HashSet<NodeId>, etypes: &HashMap<NodeId, TType>, ctx: &mut CheckContext,
) -> InitState
{
    let mut st = InitState { assigned: init_assigned.clone(), early_ret: None, super_called: init_super, reaches_end: true };
    for stmt in stmts
    {
        if !st.reaches_end { break; }
        check_read_in_stmt(stmt, self_name, &st.assigned, req_own, ctx);
        match &stmt.kind
        {
            StmtKind::Assign { target, op: None, .. } =>
            {
                if let ExprKind::Attribute { value, attr } = &target.kind
                {
                    if matches!(&value.kind, ExprKind::Name(n) if n == self_name) { st.assigned.insert(attr.clone()); }
                }
            }
            StmtKind::ExprStmt(e) =>
            {
                if is_super_init(e) { st.super_called = true; }
                if matches!(etypes.get(&e.id), Some(TType::Never)) { st.reaches_end = false; }
            }
            StmtKind::Return { .. } => { st.early_ret = merge_opt(st.early_ret, Some(st.assigned.clone())); st.reaches_end = false; }
            StmtKind::Raise { .. } | StmtKind::Break | StmtKind::Continue => { st.reaches_end = false; }
            StmtKind::If { body, orelse, .. } =>
            {
                let tb = analyze_block(body, self_name, &st.assigned, st.super_called, req_own, exh, etypes, ctx);
                let eb = analyze_block(orelse, self_name, &st.assigned, st.super_called, req_own, exh, etypes, ctx);
                let m = merge_two(tb, eb);
                st.assigned = m.assigned; st.early_ret = merge_opt(st.early_ret, m.early_ret);
                st.super_called = m.super_called; st.reaches_end = m.reaches_end;
            }
            StmtKind::Match { cases, .. } =>
            {
                let has_catch = cases.iter().any(|c| c.guard.is_none() && matches!(&c.pattern.kind, PatternKind::MatchAs { pattern: None, .. }));
                let is_exh = exh.contains(&stmt.id) || has_catch;
                let bs: Vec<InitState> = cases.iter().map(|c| analyze_block(&c.body, self_name, &st.assigned, st.super_called, req_own, exh, etypes, ctx)).collect();
                let reaches = !is_exh || bs.iter().any(|b| b.reaches_end);
                for b in &bs { st.early_ret = merge_opt(st.early_ret, b.early_ret.clone()); }
                if is_exh
                {
                    let (mut norm, mut sup_all) = (None, true);
                    for b in bs { if b.reaches_end { norm = merge_opt(norm, Some(b.assigned)); sup_all &= b.super_called; } }
                    if let Some(n) = norm { st.assigned = n; st.super_called = sup_all; }
                }
                st.reaches_end = reaches;
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                let pre_a = st.assigned.clone();
                let pre_s = st.super_called;
                let tb = analyze_block(body, self_name, &pre_a, pre_s, req_own, exh, etypes, ctx);
                let ob = if orelse.is_empty() { tb } else
                {
                    let mut early = tb.early_ret;
                    if tb.reaches_end
                    {
                        let mut o = analyze_block(orelse, self_name, &tb.assigned, tb.super_called, req_own, exh, etypes, ctx);
                        o.early_ret = merge_opt(early, o.early_ret); o
                    }
                    else { InitState { assigned: HashSet::new(), early_ret: early.take(), super_called: false, reaches_end: false } }
                };
                let mut acc = ob;
                for h in handlers
                {
                    let hb = analyze_block(&h.body, self_name, &pre_a, pre_s, req_own, exh, etypes, ctx);
                    acc = merge_two(acc, hb);
                }
                let fb = analyze_block(finalbody, self_name, &acc.assigned, acc.super_called, req_own, exh, etypes, ctx);
                st.early_ret = merge_opt(st.early_ret, acc.early_ret).map(|er| er.union(&fb.assigned).cloned().collect());
                st.assigned = fb.assigned; st.super_called = fb.super_called;
                st.reaches_end = acc.reaches_end && fb.reaches_end;
                if !fb.reaches_end { st.reaches_end = false; }
            }
            StmtKind::With { body, .. } =>
            {
                let wb = analyze_block(body, self_name, &st.assigned, st.super_called, req_own, exh, etypes, ctx);
                st.assigned = wb.assigned; st.early_ret = merge_opt(st.early_ret, wb.early_ret);
                st.super_called = wb.super_called; st.reaches_end = wb.reaches_end;
            }
            _ => {}
        }
    }
    st
}

fn merge_two(a: InitState, b: InitState) -> InitState
{
    let early = merge_opt(a.early_ret, b.early_ret);
    let (assigned, super_called) = match (a.reaches_end, b.reaches_end)
    {
        (true, true) => (a.assigned.intersection(&b.assigned).cloned().collect(), a.super_called && b.super_called),
        (true, false) => (a.assigned, a.super_called),
        (false, true) => (b.assigned, b.super_called),
        (false, false) => (HashSet::new(), false),
    };
    InitState { assigned, early_ret: early, super_called, reaches_end: a.reaches_end || b.reaches_end }
}

fn is_super_init(e: &Expr) -> bool
{
    let ExprKind::Call { func, .. } = &e.kind else { return false; };
    let ExprKind::Attribute { value, attr } = &func.kind else { return false; };
    if attr != "__init__" { return false; }
    let ExprKind::Call { func: sup, .. } = &value.kind else { return false; };
    matches!(&sup.kind, ExprKind::Name(n) if n == "super")
}
