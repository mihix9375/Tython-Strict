//! Control-flow statement checking (`if`, `while`, `for`) with loop fixed-point narrowing (`#78`–`#159`).

use std::collections::HashSet;

use crate::analysis::check_ctx::{CheckContext, LoopFrame};
use crate::analysis::dep_order::global_writes::is_statically_non_empty;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::comp::extract_dict_loop_key;
use crate::analysis::expr::runtime_checks::{async_iter_elem_type, check_truthy};
use crate::analysis::flow::{filter_flow_to_scope, invalidate_mutations, join_facts, join_flow, save_flow, FlowState};
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, combine_facts, NarrowFacts};
use crate::analysis::scope::checks::collect_target_names;
use crate::analysis::scope::ScopeId;
use crate::analysis::stmt::check_block;
use crate::analysis::stmt::ctrl_hoist::{bind_target, hoist_if_decls};
use crate::analysis::stmt::try_with::widen_loop_facts;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};

fn restore_branch_env(saved: crate::types::subtyping::TypeEnv, ctx: &mut CheckContext)
{
    let kept: Vec<_> = ctx.type_env.iter().filter(|(k, _)| crate::types::is_internal_type_key(k) && !saved.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    ctx.type_env = saved;
    for (k, v) in kept { ctx.type_env.insert(k, v); }
}

pub(super) fn run_branch(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> FlowState
{
    let (b_scope, saved_env) = (ctx.child_scope(), ctx.type_env.clone());
    ctx.flow.unassigned = init_un.clone();
    let raw = ctx.with_facts_scope(b_scope, facts, |c| { check_block(stmts, c, loader); save_flow(c) });
    restore_branch_env(saved_env, ctx);
    filter_flow_to_scope(raw, b_scope, base_un, ctx)
}

pub(super) fn run_branch_scoped(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> (FlowState, ScopeId)
{
    let (b_scope, saved_env) = (ctx.child_scope(), ctx.type_env.clone());
    ctx.flow.unassigned = init_un.clone();
    let raw = ctx.with_facts_scope(b_scope, facts, |c| { check_block(stmts, c, loader); save_flow(c) });
    restore_branch_env(saved_env, ctx);
    (filter_flow_to_scope(raw, b_scope, base_un, ctx), b_scope)
}

fn join_flows_opt(flows: &[FlowState], ctx: &CheckContext) -> Option<FlowState>
{
    let (first, rest) = flows.split_first()?;
    Some(rest.iter().fold(first.clone(), |acc, f| join_flow(&acc, f, ctx)))
}

fn merge_loop_exits(
    norm: FlowState, breaks: &[FlowState], orelse: &[Stmt], base_un: &HashSet<String>,
    inf_loop: bool, ctx: &mut CheckContext, loader: &mut ModuleLoader,
) -> FlowState
{
    let brk_opt = join_flows_opt(breaks, ctx);
    if inf_loop { return brk_opt.unwrap_or(norm); }
    let base_exit = if orelse.is_empty() { norm } else { run_branch(orelse, norm.facts, &norm.unassigned, base_un, ctx, loader) };
    match brk_opt { Some(bm) => join_flow(&base_exit, &bm, ctx), None => base_exit }
}

/// Check `if`/`elif`/`else` branches with block scoping, sound merging, and decl hoisting (`#159`).
pub(crate) fn check_if_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::If { test, body, orelse } = &stmt.kind else { return; };
    let test_t = check_expr(test, ctx, None);
    check_truthy(&test_t, test, ctx);
    let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, ctx);
    let base = save_flow(ctx);
    let (then_exit, then_scope) = run_branch_scoped(body, combine_facts(&base.facts, &tf), &base.unassigned, &base.unassigned, ctx, loader);
    let (else_exit, else_scope) = if orelse.is_empty()
    {
        (FlowState { facts: combine_facts(&base.facts, &ef), unassigned: base.unassigned.clone(), fn_aliases: base.fn_aliases.clone() }, None)
    }
    else
    {
        let (ex, es) = run_branch_scoped(orelse, combine_facts(&base.facts, &ef), &base.unassigned, &base.unassigned, ctx, loader);
        (ex, Some(es))
    };
    let then_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
    let else_t = !orelse.is_empty() && block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
    hoist_if_decls(then_scope, else_scope, then_t, else_t, ctx);
    ctx.flow = if then_t && !else_t { else_exit } else if else_t && !then_t { then_exit } else { join_flow(&then_exit, &else_exit, ctx) };
}

/// Check `while` loop test, body, and `else` with fixed-point narrowing, `del`, and `break` flows (`#151`, `#156`).
pub(crate) fn check_while_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::While { test, body, orelse } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let (mut loop_facts, mut loop_un, diag_mark) = (base.facts.clone(), base.unassigned.clone(), ctx.diagnostics.len());
    let (mut exit_ef, mut final_body_facts) = (NarrowFacts::default(), loop_facts.clone());
    let (mut final_un, mut final_breaks, mut final_written) = (loop_un.clone(), Vec::new(), HashSet::new());
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        ctx.flow.unassigned = loop_un.clone();
        let (ef, body_exit) = ctx.with_facts_scope(loop_scope, loop_facts.clone(), |c|
        {
            let test_t = check_expr(test, c, None);
            check_truthy(&test_t, test, c);
            let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, c);
            c.flow.facts = combine_facts(&c.flow.facts, &tf);
            c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1;
            (ef, save_flow(c))
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let body_term = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
        let mut next_un = loop_un.clone();
        if !body_term { next_un.extend(filtered.unassigned.iter().cloned()); }
        next_un.extend(frame.continue_unassigned.into_iter().filter(|k| ctx.scopes.lookup(ctx.scope, k).is_some()));
        final_un = next_un.clone();
        final_breaks = frame.break_flows.into_iter().map(|bf| filter_flow_to_scope(bf, loop_scope, &base.unassigned, ctx)).collect();
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        let un_changed = next_un != loop_un;
        exit_ef = ef; final_body_facts = widened.clone(); final_written = frame.written;
        if !changed && !un_changed { break; }
        loop_facts = widened; loop_un = next_un;
    }
    let (mut tvars, mut tdicts) = (HashSet::new(), HashSet::new());
    crate::analysis::flow::state::walk_expr_mutations(test, &mut tvars, &mut tdicts, true);
    let mut test_inv = base.facts.clone();
    for v in &tvars { test_inv.invalidate_var(v); }
    for d in &tdicts { test_inv.remove_dict(d); }
    crate::analysis::effects::invalidate_expr_effects(test, &mut test_inv, ctx);
    let post_facts = join_facts(&final_body_facts, &test_inv, ctx);
    let _ = final_written;
    let norm_un: HashSet<String> = base.unassigned.union(&final_un).cloned().collect();
    let norm = FlowState { facts: combine_facts(&post_facts, &exit_ef), unassigned: norm_un, fn_aliases: base.fn_aliases.clone() };
    ctx.flow = merge_loop_exits(norm, &final_breaks, orelse, &base.unassigned, matches!(test.kind, ExprKind::Bool(true)), ctx, loader);
}

/// Check `for` / `async for` loop iterable, target scoping, body, and `else` (`#151`, `#156`).
pub(crate) fn check_for_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::For { target, iter_expr, body, orelse, is_async } = &stmt.kind else { return; };
    if *is_async && !ctx.in_async { ctx.span_error(stmt.span, "TY204", "'async for' outside async function"); }
    let iter_t = check_expr(iter_expr, ctx, None);
    let elem_t = if *is_async { async_iter_elem_type(&iter_t, iter_expr, ctx) } else { iter_elem_type(&iter_t, iter_expr, ctx) };
    let base = save_flow(ctx);
    let (mut loop_facts, mut loop_un, diag_mark) = (base.facts.clone(), base.unassigned.clone(), ctx.diagnostics.len());
    let (mut final_un, mut final_raw_breaks, mut last_scope, mut final_written) = (loop_un.clone(), Vec::new(), None, HashSet::new());
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let mut iter_facts = loop_facts.clone();
        if let Some((dname, k_name)) = extract_dict_loop_key(target, iter_expr, &iter_t, ctx) { iter_facts.record_dict_key(dname.to_string(), format!("name:{k_name}")); }
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        ctx.flow.unassigned = loop_un.clone();
        bind_target(target, &elem_t, iter_expr, stmt.span.line, stmt.span.col, loop_scope, &mut iter_facts, ctx);
        let body_exit = ctx.with_facts_scope(loop_scope, iter_facts, |c|
        {
            c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1; save_flow(c)
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let body_term = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
        let mut next_un = loop_un.clone();
        if !body_term { next_un.extend(filtered.unassigned.iter().cloned()); }
        next_un.extend(frame.continue_unassigned.into_iter().filter(|k| ctx.scopes.lookup(ctx.scope, k).is_some()));
        final_un = next_un.clone(); last_scope = Some(loop_scope);
        final_raw_breaks = frame.break_flows;
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        let un_changed = next_un != loop_un;
        final_written = frame.written;
        if !changed && !un_changed { loop_facts = widened; break; }
        loop_facts = widened; loop_un = next_un;
    }
    let mut norm_un: HashSet<String> = base.unassigned.union(&final_un).cloned().collect();
    if let Some(ls) = last_scope
    {
        let mut tnames = HashSet::new();
        collect_target_names(target, &mut tnames);
        let non_empty = is_statically_non_empty(iter_expr);
        for tn in tnames
        {
            if let Some(sym) = ctx.scopes.lookup_local(ls, &tn).cloned() { if ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, &tn).is_none() { ctx.scopes.define(ctx.scope, sym); if !ctx.in_func { ctx.runtime_defined.insert(tn.clone()); } if !non_empty { norm_un.insert(tn); } } }
        }
    }
    let mut post_facts = invalidate_mutations(body, &[target], &loop_facts);
    crate::analysis::effects::invalidate_stmt_effects(body, &mut post_facts, ctx);
    for (k, v) in loop_facts.var_types_iter() { if final_written.contains(k) && post_facts.var_type(k).is_none() { post_facts.set_var_type(k.clone(), v.clone()); } }
    let final_breaks: Vec<FlowState> = match last_scope
    {
        Some(ls) => final_raw_breaks.into_iter().map(|bf| filter_flow_to_scope(bf, ls, &base.unassigned, ctx)).collect(),
        None => Vec::new(),
    };
    let norm = FlowState { facts: post_facts, unassigned: norm_un, fn_aliases: base.fn_aliases.clone() };
    ctx.flow = merge_loop_exits(norm, &final_breaks, orelse, &base.unassigned, false, ctx, loader);
}
