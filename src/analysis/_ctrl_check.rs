//! Control-flow statement checking (`if`, `while`, `for`) with loop fixed-point narrowing (`#78`, `#80`, `#95`, `#98`, `#100`, `#117`, `#122`).

use std::collections::HashSet;

use crate::analysis::_assign_check::assign_target_val;
use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::_comp_check::extract_dict_loop_key;
use crate::analysis::_flow_merge::{
    filter_flow_to_scope, invalidate_mutations, join_facts, join_flow, narrow_assigned_type,
    save_flow, FlowState,
};
use crate::analysis::_scope_checks::check_not_const_rebind;
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::{CheckContext, LoopFrame};
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{
    block_terminates_with_never, combine_facts, contains_break, drop_var_facts, extract_narrowing,
    NarrowFacts,
};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

use crate::analysis::_try_check::widen_loop_facts;
pub(crate) use crate::analysis::_try_check::check_try_stmt;

pub(crate) fn run_branch(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> FlowState
{
    let b_scope = ctx.child_scope();
    ctx.unassigned = init_un.clone();
    let raw = ctx.with_facts_scope(b_scope, facts, |c| { check_block(stmts, c, loader); save_flow(c) });
    filter_flow_to_scope(raw, b_scope, base_un, ctx)
}

/// Check `if`/`elif`/`else` branches with block scoping and sound flow merging (`#19`, `#25`, `#32`, `#53`).
pub(crate) fn check_if_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::If { test, body, orelse } = &stmt.kind else { return; };
    check_expr(test, ctx, None);
    let (tf, ef) = extract_narrowing(test, &|n| ctx.lookup_var(n), &|e| resolve_type_expr(e, ctx), &ctx.type_env);
    let base = save_flow(ctx);
    let then_exit = run_branch(body, combine_facts(&base.facts, &tf), &base.unassigned, &base.unassigned, ctx, loader);
    let else_exit = if orelse.is_empty()
    {
        FlowState { facts: combine_facts(&base.facts, &ef), unassigned: base.unassigned.clone() }
    }
    else { run_branch(orelse, combine_facts(&base.facts, &ef), &base.unassigned, &base.unassigned, ctx, loader) };
    let then_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types);
    let else_t = !orelse.is_empty() && block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types);
    let merged = if then_t && !else_t { else_exit } else if else_t && !then_t { then_exit } else { join_flow(&then_exit, &else_exit, ctx) };
    ctx.facts = merged.facts;
    ctx.unassigned = merged.unassigned;
}

/// Check `while` loop test, body, and `else` with fixed-point narrowing (`#78`, `#95`, `#100`).
pub(crate) fn check_while_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::While { test, body, orelse } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let mut loop_facts = base.facts.clone();
    let diag_mark = ctx.diagnostics.len();
    let mut exit_ef = NarrowFacts::default();
    let mut final_body_facts = loop_facts.clone();
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        let (ef, body_exit) = ctx.with_facts_scope(loop_scope, loop_facts.clone(), |c|
        {
            check_expr(test, c, None);
            let (tf, ef) = extract_narrowing(test, &|n| c.lookup_var(n), &|e| resolve_type_expr(e, c), &c.type_env);
            c.facts = combine_facts(&c.facts, &tf);
            c.loop_depth += 1;
            check_block(body, c, loader);
            c.loop_depth -= 1;
            (ef, save_flow(c))
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        exit_ef = ef;
        final_body_facts = widened.clone();
        if !changed { break; }
        loop_facts = widened;
    }
    let test_inv = invalidate_mutations(std::slice::from_ref(stmt), &[], &base.facts);
    let mut post_facts = join_facts(&final_body_facts, &test_inv, ctx);
    for (k, v) in &final_body_facts.var_types { if !post_facts.var_types.contains_key(k) { post_facts.var_types.insert(k.clone(), v.clone()); } }
    let mut out_facts = if !contains_break(body) { combine_facts(&post_facts, &exit_ef) } else { post_facts };
    if !orelse.is_empty()
    {
        let else_exit = run_branch(orelse, out_facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
        out_facts = if contains_break(body) { join_facts(&out_facts, &else_exit.facts, ctx) } else { else_exit.facts };
    }
    ctx.unassigned = base.unassigned;
    ctx.facts = out_facts;
}

/// Check `for` / `async for` loop iterable, target scoping, body, and `else` (`#80`, `#98`, `#100`, `#117`, `#122`).
pub(crate) fn check_for_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::For { target, iter_expr, body, orelse, is_async } = &stmt.kind else { return; };
    if *is_async && !ctx.in_async { ctx.span_error(stmt.span, "TY204", "'async for' outside async function"); }
    let iter_t = check_expr(iter_expr, ctx, None);
    let elem_t = iter_elem_type(&iter_t, iter_expr, ctx);
    let base = save_flow(ctx);
    let mut loop_facts = base.facts.clone();
    let diag_mark = ctx.diagnostics.len();
    for _ in 0..3
    {
        ctx.diagnostics.truncate(diag_mark);
        let mut iter_facts = loop_facts.clone();
        if let Some((dname, k_name)) = extract_dict_loop_key(target, iter_expr, &iter_t, ctx)
        {
            iter_facts.dict_keys.entry(dname.to_string()).or_default().insert(format!("name:{k_name}"));
        }
        let loop_scope = ctx.child_scope();
        ctx.loop_frames.push(LoopFrame::default());
        ctx.unassigned = base.unassigned.clone();
        bind_target(target, &elem_t, iter_expr, stmt.span.line, stmt.span.col, loop_scope, &mut iter_facts, ctx);
        let body_exit = ctx.with_facts_scope(loop_scope, iter_facts, |c|
        {
            c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1; save_flow(c)
        });
        let frame = ctx.loop_frames.pop().unwrap_or_default();
        let filtered = filter_flow_to_scope(body_exit, loop_scope, &base.unassigned, ctx);
        let (widened, changed) = widen_loop_facts(&loop_facts, &filtered.facts, &frame.written, ctx);
        if !changed { loop_facts = widened; break; }
        loop_facts = widened;
    }
    ctx.unassigned = base.unassigned.clone();
    let mut post_facts = invalidate_mutations(body, &[target], &loop_facts);
    for (k, v) in &loop_facts.var_types { post_facts.var_types.entry(k.clone()).or_insert_with(|| v.clone()); }
    if !orelse.is_empty()
    {
        let else_exit = run_branch(orelse, post_facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
        post_facts = join_facts(&post_facts, &else_exit.facts, ctx);
    }
    ctx.facts = post_facts;
}

/// Bind `for` or `with` target variables (honoring fn-scope shadowing `#98`, drop stale facts `#73`, check sub/attr `#80`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bind_target(
    target: &Expr, elem_t: &TType, val_expr: &Expr, line: usize, col: usize,
    dst_scope: ScopeId, facts: &mut NarrowFacts, ctx: &mut CheckContext,
)
{
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            let existing = if ctx.in_func && !ctx.fn_explicit_outer.contains(id)
            {
                ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, id).cloned()
            }
            else { ctx.scopes.lookup(ctx.scope, id).cloned() };
            match existing
            {
                None => { ctx.scopes.define(dst_scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false)); }
                Some(sym) => if check_not_const_rebind(id, target.span, ctx)
                {
                    if !is_assignable(elem_t, &sym.ty, &ctx.type_env) { ctx.error(line, col, "TY204", format!("Target '{id}' type mismatch")); }
                    *facts = drop_var_facts(facts, id);
                    if let Some(nt) = narrow_assigned_type(&sym.ty, elem_t, &ctx.type_env) { facts.var_types.insert(id.clone(), nt); }
                    ctx.unassigned.remove(id);
                    ctx.record_loop_write(id);
                },
            }
        }
        ExprKind::Subscript { .. } | ExprKind::Attribute { .. } => assign_target_val(target, elem_t, val_expr, target.span, ctx),
        ExprKind::Starred(inner) => bind_target(inner, &TType::List(Box::new(elem_t.clone())), val_expr, line, col, dst_scope, facts, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len()
                {
                    for (sub, st) in elts.iter().zip(elems.iter()) { bind_target(sub, st, val_expr, line, col, dst_scope, facts, ctx); }
                    return;
                }
            }
            let u = match &res
            {
                TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e) => (**e).clone(),
                TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()),
                _ => TType::Unknown,
            };
            for sub in elts { bind_target(sub, &u, val_expr, line, col, dst_scope, facts, ctx); }
        }
        _ => {}
    }
}
