//! Control-flow statement checking (`if`, `while`, `for`, `try`) for Tython.

use std::collections::{BTreeSet, HashSet};

use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::_comp_check::extract_dict_iter_name;
use crate::analysis::_flow_merge::{
    filter_flow_to_scope, invalidate_mutations, join_flow, narrow_assigned_type, save_flow, FlowState,
};
use crate::analysis::_scope_checks::check_not_const_rebind;
use crate::analysis::builtins::{lookup_builtin_value, resolve_type_expr};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, combine_facts, contains_break, extract_narrowing, NarrowFacts};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

fn run_branch(stmts: &[Stmt], facts: NarrowFacts, init_un: &HashSet<String>, base_un: &HashSet<String>, ctx: &mut CheckContext, loader: &mut ModuleLoader) -> FlowState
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

/// Check `while` loop test and body with pre-invalidation and `loop_depth` (`#22`, `#23`, `#46`, `#53`).
pub(crate) fn check_while_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::While { test, body } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let pre_facts = invalidate_mutations(body, &[], &base.facts);
    let loop_scope = ctx.child_scope();
    let exit_ef = ctx.with_facts_scope(loop_scope, pre_facts.clone(), |c|
    {
        check_expr(test, c, None);
        let (tf, ef) = extract_narrowing(test, &|n| c.lookup_var(n), &|e| resolve_type_expr(e, c), &c.type_env);
        c.facts = combine_facts(&c.facts, &tf);
        c.loop_depth += 1;
        check_block(body, c, loader);
        c.loop_depth -= 1;
        ef
    });
    ctx.unassigned = base.unassigned;
    ctx.facts = if !contains_break(body) { combine_facts(&pre_facts, &exit_ef) } else { pre_facts };
}

/// Check `for` loop iterable, target scoping, body, and `else` (`#8`, `#22`, `#23`, `#32`, `#46`, `#51`, `#53`).
pub(crate) fn check_for_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::For { target, iter_expr, body, orelse } = &stmt.kind else { return; };
    let iter_t = check_expr(iter_expr, ctx, None);
    let elem_t = iter_elem_type(&iter_t, iter_expr, ctx);
    let base = save_flow(ctx);
    let mut loop_facts = invalidate_mutations(body, &[target], &base.facts);
    if let (ExprKind::Name(k), Some(dname)) = (&target.kind, extract_dict_iter_name(iter_expr, &iter_t, ctx))
    {
        loop_facts.dict_keys.entry(dname.to_string()).or_default().insert(format!("name:{k}"));
    }
    let loop_scope = ctx.child_scope();
    bind_target(target, &elem_t, stmt.span.line, stmt.span.col, loop_scope, &mut loop_facts, ctx);
    ctx.with_facts_scope(loop_scope, loop_facts, |c| { c.loop_depth += 1; check_block(body, c, loader); c.loop_depth -= 1; });
    ctx.unassigned = base.unassigned.clone();
    let mut post_facts = invalidate_mutations(body, &[target], &base.facts);
    if !orelse.is_empty()
    {
        let else_scope = ctx.child_scope();
        ctx.with_facts_scope(else_scope, post_facts.clone(), |c| check_block(orelse, c, loader));
        ctx.unassigned = base.unassigned;
        post_facts = invalidate_mutations(orelse, &[], &post_facts);
    }
    ctx.facts = post_facts;
}

/// Bind `for` or `with` target variables into `dst_scope` (reusing outer `Let` if present).
pub(crate) fn bind_target(target: &Expr, elem_t: &TType, line: usize, col: usize, dst_scope: ScopeId, facts: &mut NarrowFacts, ctx: &mut CheckContext)
{
    match &target.kind
    {
        ExprKind::Name(id) => match ctx.scopes.lookup(ctx.scope, id).cloned()
        {
            None => { ctx.scopes.define(dst_scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false)); }
            Some(sym) => if check_not_const_rebind(id, target.span, ctx)
            {
                if !is_assignable(elem_t, &sym.ty, &ctx.type_env) { ctx.error(line, col, "TY204", format!("Target '{id}' type mismatch")); }
                else if let Some(nt) = narrow_assigned_type(&sym.ty, elem_t, &ctx.type_env) { facts.var_types.insert(id.clone(), nt); }
                ctx.unassigned.remove(id);
            },
        },
        ExprKind::Starred(inner) => bind_target(inner, &TType::List(Box::new(elem_t.clone())), line, col, dst_scope, facts, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len()
                {
                    for (sub, st) in elts.iter().zip(elems.iter()) { bind_target(sub, st, line, col, dst_scope, facts, ctx); }
                    return;
                }
            }
            let u = match &res
            {
                TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e) => (**e).clone(),
                TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()),
                _ => TType::Unknown,
            };
            for sub in elts { bind_target(sub, &u, line, col, dst_scope, facts, ctx); }
        }
        _ => {}
    }
}

/// Check `try`/`except`/`else`/`finally` blocks, forbid bare `except:` (`TY302`), and isolate facts (`#22`, `#53`).
pub(crate) fn check_try_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Try { body, handlers, orelse, finalbody } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let mut try_exit = run_branch(body, base.facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
    let mut post_facts = invalidate_mutations(body, &[], &base.facts);
    if !orelse.is_empty()
    {
        try_exit = run_branch(orelse, try_exit.facts.clone(), &try_exit.unassigned, &base.unassigned, ctx, loader);
        post_facts = invalidate_mutations(orelse, &[], &post_facts);
    }
    let norm_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types)
        || (!orelse.is_empty() && block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types));
    let mut exit_un: BTreeSet<String> = if norm_t { BTreeSet::new() } else { try_exit.unassigned.into_iter().collect() };

    for h in handlers
    {
        let exc_t = if let Some(exc) = &h.exc_type
        {
            match check_expr(exc, ctx, None)
            {
                TType::Tuple { elems, .. } => make_union(elems.into_iter().map(|e| if let TType::Type(i) = e { *i } else { e }).collect()),
                TType::Type(i) => *i,
                other => other,
            }
        }
        else { ctx.span_error(h.span, "TY302", "Bare 'except:' is forbidden; specify exception type"); lookup_builtin_value("Exception").unwrap_or(TType::Unknown) };
        let h_scope = ctx.child_scope();
        ctx.unassigned = base.unassigned.clone();
        if let Some(h_name) = &h.name
        {
            if check_not_const_rebind(h_name, h.span, ctx)
            {
                ctx.unassigned.remove(h_name);
                ctx.scopes.define(h_scope, Symbol::new(h_name, exc_t, SymbolKind::Let, h.span.line, h.span.col, false));
            }
        }
        let h_raw = ctx.with_facts_scope(h_scope, post_facts.clone(), |c| { check_block(&h.body, c, loader); save_flow(c) });
        let h_exit = filter_flow_to_scope(h_raw, h_scope, &base.unassigned, ctx);
        if !block_terminates_with_never(&h.body, &ctx.exhausted_matches, &ctx.expr_types) { exit_un.extend(h_exit.unassigned); }
        post_facts = invalidate_mutations(&h.body, &[], &post_facts);
    }
    if !finalbody.is_empty()
    {
        let fin_exit = run_branch(finalbody, post_facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
        for v in &base.unassigned { if !fin_exit.unassigned.contains(v) { exit_un.remove(v); } }
        post_facts = invalidate_mutations(finalbody, &[], &post_facts);
    }
    ctx.facts = post_facts;
    ctx.unassigned = exit_un.into_iter().collect();
}
