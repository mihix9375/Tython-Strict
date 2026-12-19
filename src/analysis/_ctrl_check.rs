//! Control-flow statement checking (`if`, `while`, `for`) with loop fixed-point narrowing (`#78`, `#80`, `#95`, `#98`, `#100`, `#117`, `#122`, `#151`, `#156`, `#159`).

use std::collections::HashSet;

use crate::analysis::_ctrl_hoist::hoist_if_decls;
pub(crate) use crate::analysis::_ctrl_hoist::bind_target;
use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::_comp_check::extract_dict_loop_key;
use crate::analysis::_flow_merge::{
    filter_flow_to_scope, invalidate_mutations, join_facts, join_flow, save_flow, FlowState,
};
use crate::analysis::check_ctx::{CheckContext, LoopFrame};
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{
    block_terminates_with_never, combine_facts, contains_break, NarrowFacts,
};
use crate::analysis::scope::ScopeId;
use crate::analysis::stmt_check::check_block;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};

use crate::analysis::_try_check::widen_loop_facts;
pub(crate) use crate::analysis::_try_check::check_try_stmt;

pub(crate) fn run_branch(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> FlowState
{
    let b_scope = ctx.child_scope();
    ctx.unassigned = init_un.clone();
    let raw = ctx.with_facts_scope(b_scope, facts, |c| { check_block(stmts, c, loader); save_flow(c) });
    filter_flow_to_scope(raw, b_scope, base_un, ctx)
}

pub(crate) fn run_branch_scoped(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> (FlowState, ScopeId)
{
    let b_scope = ctx.child_scope();
    ctx.unassigned = init_un.clone();
    let raw = ctx.with_facts_scope(b_scope, facts, |c| { check_block(stmts, c, loader); save_flow(c) });
    (filter_flow_to_scope(raw, b_scope, base_un, ctx), b_scope)
}

fn join_flows_opt(flows: &[FlowState], ctx: &CheckContext) -> Option<FlowState>
{
    let (first, rest) = flows.split_first()?;
    Some(rest.iter().fold(first.clone(), |acc, f| join_flow(&acc, f, ctx)))
}

/// Check `if`/`elif`/`else` branches with block scoping, sound merging, and decl hoisting (`#159`).
pub(crate) fn check_if_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::If { test, body, orelse } = &stmt.kind else { return; };
    let test_t = check_expr(test, ctx, None);
    crate::analysis::_order_check_ext::check_truthy(&test_t, test, ctx);
    let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, ctx);
    let base = save_flow(ctx);
    let (then_exit, then_scope) = run_branch_scoped(body, combine_facts(&base.facts, &tf), &base.unassigned, &base.unassigned, ctx, loader);
    let (else_exit, else_scope) = if orelse.is_empty()
    {
        (FlowState { facts: combine_facts(&base.facts, &ef), unassigned: base.unassigned.clone() }, None)
    }
    else
    {
        let (ex, es) = run_branch_scoped(orelse, combine_facts(&base.facts, &ef), &base.unassigned, &base.unassigned, ctx, loader);
        (ex, Some(es))
    };
    let then_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types);
    let else_t = !orelse.is_empty() && block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types);
    hoist_if_decls(then_scope, else_scope, then_t, else_t, ctx);
    let merged = if then_t && !else_t { else_exit } else if else_t && !then_t { then_exit } else { join_flow(&then_exit, &else_exit, ctx) };
    ctx.facts = merged.facts;
    ctx.unassigned = merged.unassigned;
}

/// Check `while` loop test, body, and `else` with fixed-point narrowing, `del`, and `break` flows (`#151`, `#156`).
pub(crate) fn check_while_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::While { test, body, orelse } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let (mut loop_facts, mut loop_un, diag_mark) = (base.facts.clone(), base.unassigned.clone(), ctx.diagnostics.len());
    let (mut exit_ef, mut final_body_facts) = (NarrowFacts::default(), loop_facts.clone());
    let (mut final_un, mut final_breaks) = (loop_un.clone(), Vec::new());
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        ctx.unassigned = loop_un.clone();
        let (ef, body_exit) = ctx.with_facts_scope(loop_scope, loop_facts.clone(), |c|
        {
            let test_t = check_expr(test, c, None);
            crate::analysis::_order_check_ext::check_truthy(&test_t, test, c);
            let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, c);
            c.facts = combine_facts(&c.facts, &tf);
            c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1;
            (ef, save_flow(c))
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let body_term = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types);
        let mut next_un = loop_un.clone();
        if !body_term { next_un.extend(filtered.unassigned.iter().cloned()); }
        next_un.extend(frame.continue_unassigned.into_iter().filter(|k| ctx.scopes.lookup(ctx.scope, k).is_some()));
        final_un = next_un.clone();
        final_breaks = frame.break_flows.into_iter().map(|bf| filter_flow_to_scope(bf, loop_scope, &base.unassigned, ctx)).collect();
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        let un_changed = next_un != loop_un;
        exit_ef = ef; final_body_facts = widened.clone();
        if !changed && !un_changed { break; }
        loop_facts = widened; loop_un = next_un;
    }
    let test_inv = invalidate_mutations(std::slice::from_ref(stmt), &[], &base.facts);
    let mut post_facts = join_facts(&final_body_facts, &test_inv, ctx);
    for (k, v) in &final_body_facts.var_types { post_facts.var_types.entry(k.clone()).or_insert_with(|| v.clone()); }
    let has_brk = contains_break(body);
    let mut out_un: HashSet<String> = base.unassigned.union(&final_un).cloned().collect();
    let mut out_facts = if !has_brk { combine_facts(&post_facts, &exit_ef) } else { post_facts };
    for bf in &final_breaks { for k in &bf.unassigned { out_un.insert(k.clone()); out_facts.var_types.remove(k); } }
    if matches!(test.kind, ExprKind::Bool(true))
    {
        if let Some(bm) = join_flows_opt(&final_breaks, ctx) { out_facts = bm.facts; out_un = bm.unassigned; }
    }
    else if !orelse.is_empty()
    {
        let else_exit = run_branch(orelse, out_facts.clone(), &out_un, &base.unassigned, ctx, loader);
        if has_brk
        {
            let bm = join_flows_opt(&final_breaks, ctx).unwrap_or(FlowState { facts: out_facts, unassigned: out_un.clone() });
            out_facts = join_facts(&bm.facts, &else_exit.facts, ctx); out_un = bm.unassigned.union(&else_exit.unassigned).cloned().collect();
        }
        else { out_facts = else_exit.facts; out_un = else_exit.unassigned; }
    }
    ctx.unassigned = out_un;
    ctx.facts = out_facts;
}

/// Check `for` / `async for` loop iterable, target scoping, body, and `else` (`#151`, `#156`).
pub(crate) fn check_for_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::For { target, iter_expr, body, orelse, is_async } = &stmt.kind else { return; };
    if *is_async && !ctx.in_async { ctx.span_error(stmt.span, "TY204", "'async for' outside async function"); }
    let iter_t = check_expr(iter_expr, ctx, None);
    let elem_t = if *is_async { crate::analysis::_order_check_ext::async_iter_elem_type(&iter_t, iter_expr, ctx) } else { iter_elem_type(&iter_t, iter_expr, ctx) };
    let base = save_flow(ctx);
    let (mut loop_facts, mut loop_un, diag_mark) = (base.facts.clone(), base.unassigned.clone(), ctx.diagnostics.len());
    let (mut final_un, mut final_breaks, mut last_scope) = (loop_un.clone(), Vec::new(), None);
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let mut iter_facts = loop_facts.clone();
        if let Some((dname, k_name)) = extract_dict_loop_key(target, iter_expr, &iter_t, ctx) { iter_facts.dict_keys.entry(dname.to_string()).or_default().insert(format!("name:{k_name}")); }
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        ctx.unassigned = loop_un.clone();
        bind_target(target, &elem_t, iter_expr, stmt.span.line, stmt.span.col, loop_scope, &mut iter_facts, ctx);
        let body_exit = ctx.with_facts_scope(loop_scope, iter_facts, |c|
        {
            c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1; save_flow(c)
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let body_term = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types);
        let mut next_un = loop_un.clone();
        if !body_term { next_un.extend(filtered.unassigned.iter().cloned()); }
        next_un.extend(frame.continue_unassigned.into_iter().filter(|k| ctx.scopes.lookup(ctx.scope, k).is_some()));
        final_un = next_un.clone(); last_scope = Some(loop_scope);
        final_breaks = frame.break_flows.into_iter().map(|bf| filter_flow_to_scope(bf, loop_scope, &base.unassigned, ctx)).collect();
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        let un_changed = next_un != loop_un;
        if !changed && !un_changed { loop_facts = widened; break; }
        loop_facts = widened; loop_un = next_un;
    }
    let mut out_un: HashSet<String> = base.unassigned.union(&final_un).cloned().collect();
    if let Some(ls) = last_scope
    {
        let mut tnames = HashSet::new();
        crate::analysis::_scope_checks::collect_target_names(target, &mut tnames);
        let non_empty = crate::analysis::_order_extra::is_statically_non_empty(iter_expr);
        for tn in tnames
        {
            if let Some(sym) = ctx.scopes.lookup_local(ls, &tn).cloned() { if ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, &tn).is_none() { ctx.scopes.define(ctx.scope, sym); if !ctx.in_func { ctx.runtime_defined.insert(tn.clone()); } if !non_empty { out_un.insert(tn); } } }
        }
    }
    let mut post_facts = invalidate_mutations(body, &[target], &loop_facts);
    for (k, v) in &loop_facts.var_types { post_facts.var_types.entry(k.clone()).or_insert_with(|| v.clone()); }
    for bf in &final_breaks { for k in &bf.unassigned { out_un.insert(k.clone()); post_facts.var_types.remove(k); } }
    if !orelse.is_empty()
    {
        let else_exit = run_branch(orelse, post_facts.clone(), &out_un, &base.unassigned, ctx, loader);
        if contains_break(body)
        {
            let bm = join_flows_opt(&final_breaks, ctx).unwrap_or(FlowState { facts: post_facts, unassigned: out_un.clone() });
            post_facts = join_facts(&bm.facts, &else_exit.facts, ctx); out_un = bm.unassigned.union(&else_exit.unassigned).cloned().collect();
        }
        else { post_facts = else_exit.facts; out_un = else_exit.unassigned; }
    }
    ctx.unassigned = out_un;
    ctx.facts = post_facts;
}
