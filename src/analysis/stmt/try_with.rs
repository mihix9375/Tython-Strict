//! `try`/`except`/`else`/`finally` and `with`/`async with` flow checking (`#66`, `#72`, `#73`, `#81`, `#116`, `#122`).

use std::collections::{BTreeSet, HashSet};

use crate::analysis::builtins::lookup_builtin_value;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::effects::{invalidate_cm_enter, invalidate_cm_hook, invalidate_stmt_effects, EffectEnv};
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::guard::require_usable;
use crate::analysis::flow::{filter_flow_to_scope, invalidate_mutations, join_facts, save_flow, FlowState};
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, drop_var_facts, NarrowFacts};
use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::analysis::stmt::check_block;
use crate::analysis::stmt::ctrl::{run_branch, run_branch_scoped};
use crate::analysis::stmt::try_star::{check_except_star_body, cm_can_suppress, is_exc_group_type};
use crate::analysis::stmt::ctrl_hoist::{bind_target, hoist_try_decls};
use crate::analysis::type_subst::collect_class_members;
use crate::syntax::ast::{Expr, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, TType};

/// Check `try`/`except`/`else`/`finally`, forbid bare `except:` (`TY302`), and join surviving facts.
pub(super) fn check_try_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Try { body, handlers, orelse, finalbody } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let (mut try_exit, try_scope) = run_branch_scoped(body, base.facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
    let mut body_inv = invalidate_mutations(body, &[], &base.facts);
    invalidate_stmt_effects(body, &mut body_inv, ctx);
    body_inv.intersect_surviving(&try_exit.facts);
    let mut norm_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
    if !orelse.is_empty() && !norm_t
    {
        try_exit = run_branch(orelse, try_exit.facts.clone(), &try_exit.unassigned, &base.unassigned, ctx, loader);
        norm_t = block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with);
    }

    let mut exit_facts: Option<NarrowFacts> = if norm_t { None } else { Some(try_exit.facts.clone()) };
    let mut exit_un: BTreeSet<String> = if norm_t { BTreeSet::new() } else { try_exit.unassigned.into_iter().collect() };
    let mut hoist_scopes: Vec<(ScopeId, Option<String>)> = Vec::new();
    if !norm_t { hoist_scopes.push((try_scope, None)); }
    let (mut star_facts, mut star_un) = (body_inv.clone(), base.unassigned.clone());

    for h in handlers
    {
        let exc_t = if let Some(exc) = &h.exc_type
        {
            let et = match check_expr(exc, ctx, None)
            {
                TType::Tuple { elems, .. } => make_union(elems.into_iter().map(|e| if let TType::Type(i) = e { *i } else { e }).collect()),
                TType::Type(i) => *i,
                other => other,
            };
            if !matches!(resolve_type(&et, &ctx.type_env), TType::Unknown | TType::Error | TType::Never)
                && !crate::analysis::stmt::derives_base_exception(&et, false, &ctx.type_env)
            { ctx.expr_error(exc, "TY204", format!("Exception type must derive from BaseException, got '{}'", format_type(&et))); }
            if h.is_star
            {
                if is_exc_group_type(&et, &ctx.type_env) { ctx.expr_error(exc, "TY204", "catching ExceptionGroup or BaseExceptionGroup with 'except*' is not allowed"); }
                crate::analysis::builtins::exception_group_type("ExceptionGroup", et)
            }
            else { et }
        }
        else { ctx.span_error(h.span, "TY302", "Bare 'except:' is forbidden; specify exception type"); lookup_builtin_value("Exception").unwrap_or(TType::Unknown) };
        if h.is_star { check_except_star_body(&h.body, ctx); }
        let h_scope = ctx.child_scope();
        let shadowed_outer = h.name.as_ref().is_some_and(|n| ctx.scopes.lookup(ctx.scope, n).is_some());
        ctx.flow.unassigned = if h.is_star { star_un.clone() } else { base.unassigned.clone() };
        if let Some(h_name) = &h.name
        {
            if check_not_const_rebind(h_name, h.span, ctx)
            {
                ctx.flow.unassigned.remove(h_name);
                ctx.scopes.define(h_scope, Symbol::new(h_name, exc_t, SymbolKind::Let, h.span.line, h.span.col, false));
            }
        }
        let h_in = if h.is_star { star_facts.clone() } else { body_inv.clone() };
        let h_raw = ctx.with_facts_scope(h_scope, h_in, |c| { check_block(&h.body, c, loader); save_flow(c) });
        let mut h_exit: FlowState = filter_flow_to_scope(h_raw, h_scope, &base.unassigned, ctx);
        if shadowed_outer
        {
            if let Some(h_name) = &h.name
            {
                h_exit.unassigned.insert(h_name.clone());
                h_exit.facts = drop_var_facts(&h_exit.facts, h_name);
            }
        }
        if h.is_star { star_facts = join_facts(&star_facts, &h_exit.facts, ctx); star_un.extend(h_exit.unassigned.iter().cloned()); }
        if !block_terminates_with_never(&h.body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with)
        {
            hoist_scopes.push((h_scope, h.name.clone()));
            exit_un.extend(h_exit.unassigned);
            exit_facts = Some(match exit_facts { Some(prev) => join_facts(&prev, &h_exit.facts, ctx), None => h_exit.facts });
        }
    }

    let mut final_facts = exit_facts.unwrap_or(body_inv);
    if !finalbody.is_empty()
    {
        let pre_fin_un: HashSet<String> = exit_un.iter().cloned().collect();
        let fin_exit = run_branch(finalbody, final_facts.clone(), &pre_fin_un, &pre_fin_un, ctx, loader);
        final_facts = fin_exit.facts;
        exit_un = fin_exit.unassigned.into_iter().collect();
    }
    hoist_try_decls(&hoist_scopes, ctx);
    ctx.flow.facts = final_facts;
    ctx.flow.unassigned = exit_un.into_iter().collect();
}

/// Widen narrowed types, dict-key facts, and `excluded_int` across a loop iteration (`#78`, `#100`).
pub(super) fn widen_loop_facts(entry: &NarrowFacts, body_exit: &NarrowFacts, written: &HashSet<String>, ctx: &CheckContext) -> (NarrowFacts, bool)
{
    entry.widen_loop(body_exit, written, &ctx.scopes, ctx.scope)
}

fn check_context_manager(ctx_t: &TType, expr: &Expr, is_async: bool, ctx: &mut CheckContext) -> TType
{
    let (enter_m, exit_m) = if is_async { ("__aenter__", "__aexit__") } else { ("__enter__", "__exit__") };
    if matches!(resolve_type(ctx_t, &ctx.type_env), TType::Never) { return TType::Never; }
    let Some(res) = require_usable(ctx_t, expr, "use as a context manager", ctx) else { return TType::Never; };
    match &res
    {
        TType::Union(ms) => make_union(ms.iter().map(|m| check_context_manager(&resolve_type(m, &ctx.type_env), expr, is_async, ctx)).collect()),
        TType::Class(_) | TType::Interface(_) =>
        {
            let (_, methods) = collect_class_members(&res, &ctx.type_env);
            if let (Some(em), true) = (methods.get(enter_m), methods.contains_key(exit_m))
            {
                let raw_ret = (*em.ret).clone();
                let unfolded = match &res { TType::Class(c) => crate::types::unfold::unfold_self_type(&raw_ret, &res, &c.name), _ => raw_ret };
                if is_async && !em.is_async { if let TType::Awaitable(inner) = resolve_type(&unfolded, &ctx.type_env) { return *inner; } }
                unfolded
            }
            else
            {
                ctx.expr_error(expr, "TY204", format!("Type '{}' is not a valid context manager (missing {enter_m}/{exit_m})", format_type(&res)));
                TType::Never
            }
        }
        other => { ctx.expr_error(expr, "TY204", format!("Type '{}' is not a context manager", format_type(other))); TType::Never }
    }
}

/// Check `with` / `async with` context manager protocols and target narrowing (`#72`, `#73`, `#122`).
pub(super) fn check_with_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::With { items, body, is_async } = &stmt.kind else { return; };
    if *is_async && !ctx.in_async { ctx.span_error(stmt.span, "TY204", "'async with' outside async function"); }
    let base = save_flow(ctx);
    let with_scope = ctx.child_scope();
    let (mut targets, mut cm_types, mut with_facts, mut any_suppress) = (Vec::new(), Vec::new(), base.facts.clone(), false);
    let prev_scope = std::mem::replace(&mut ctx.scope, with_scope);
    for item in items
    {
        let ctx_t = resolve_type(&check_expr(&item.context, ctx, None), &ctx.type_env);
        let bind_t = check_context_manager(&ctx_t, &item.context, *is_async, ctx);
        any_suppress |= cm_can_suppress(&ctx_t, *is_async, &ctx.type_env);
        let hook = if *is_async { "__aenter__" } else { "__enter__" };
        invalidate_cm_enter(&ctx_t, hook, ctx);
        with_facts = ctx.flow.facts.clone();
        cm_types.push(ctx_t);
        if let Some(ref tgt) = item.target
        {
            targets.push(tgt);
            bind_target(tgt, &bind_t, &item.context, stmt.span.line, stmt.span.col, with_scope, &mut with_facts, ctx);
            ctx.flow.facts = with_facts.clone();
        }
    }
    ctx.scope = prev_scope;
    if any_suppress { ctx.can_suppress_with.insert(stmt.id); }
    let after_items = ctx.flow.facts.clone();
    let body_exit = ctx.with_facts_scope(with_scope, with_facts, |c| { check_block(body, c, loader); save_flow(c) });
    let filtered = filter_flow_to_scope(body_exit, with_scope, &base.unassigned, ctx);
    let mut out_facts = if any_suppress
    {
        ctx.flow.unassigned = base.unassigned.union(&filtered.unassigned).cloned().collect();
        let mut f = invalidate_mutations(body, &targets, &after_items);
        invalidate_stmt_effects(body, &mut f, ctx);
        f.intersect_surviving(&filtered.facts);
        f
    }
    else { ctx.flow.unassigned = filtered.unassigned; filtered.facts };
    let eff_env = EffectEnv::from_ctx(ctx);
    let mut dropped = Vec::new();
    for ct in &cm_types { dropped.extend(invalidate_cm_hook(ct, if *is_async { "__aexit__" } else { "__exit__" }, &mut out_facts, &eff_env)); }
    for v in dropped { for f in ctx.loop_frames.iter_mut() { f.written.insert(v.clone()); } }
    ctx.flow.facts = out_facts;
}
