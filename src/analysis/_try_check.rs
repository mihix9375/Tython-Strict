//! `try`/`except`/`else`/`finally` flow checking (`#66`, `#81`, `#116`).

use std::collections::{BTreeSet, HashSet};

use crate::analysis::_ctrl_check::{bind_target, run_branch, run_branch_scoped};
use crate::analysis::_ctrl_hoist::hoist_try_decls;
use crate::analysis::_flow_merge::{
    filter_flow_to_scope, invalidate_mutations, join_facts, save_flow, FlowState,
};
use crate::analysis::_scope_checks::check_not_const_rebind;
use crate::analysis::builtins::{is_possibly_none, lookup_builtin_value};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, drop_var_facts, NarrowFacts};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::analysis::type_subst::collect_class_members;
use crate::syntax::ast::{Expr, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, TType};

/// Check `try`/`except`/`else`/`finally`, forbid bare `except:` (`TY302`), and join surviving facts (`#66`, `#81`, `#116`).
pub(crate) fn check_try_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Try { body, handlers, orelse, finalbody } = &stmt.kind else { return; };
    let base = save_flow(ctx);
    let (mut try_exit, try_scope) = run_branch_scoped(body, base.facts.clone(), &base.unassigned, &base.unassigned, ctx, loader);
    let mut body_inv = invalidate_mutations(body, &[], &base.facts);
    crate::analysis::_call_inval_ext::invalidate_stmt_facts(body, &mut body_inv, ctx);
    crate::analysis::_flow_merge::intersect_surviving_facts(&mut body_inv, &try_exit.facts);
    let mut norm_t = block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types);
    if !orelse.is_empty() && !norm_t
    {
        try_exit = run_branch(orelse, try_exit.facts.clone(), &try_exit.unassigned, &base.unassigned, ctx, loader);
        norm_t = block_terminates_with_never(orelse, &ctx.exhausted_matches, &ctx.expr_types);
    }

    let mut exit_facts: Option<NarrowFacts> = if norm_t { None } else { Some(try_exit.facts.clone()) };
    let mut exit_un: BTreeSet<String> = if norm_t { BTreeSet::new() } else { try_exit.unassigned.into_iter().collect() };
    let mut hoist_scopes: Vec<(crate::analysis::scope::ScopeId, Option<String>)> = Vec::new();
    if !norm_t { hoist_scopes.push((try_scope, None)); }
    let mut any_reaches = !norm_t;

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
        let shadowed_outer = h.name.as_ref().is_some_and(|n| ctx.scopes.lookup(ctx.scope, n).is_some());
        ctx.unassigned = base.unassigned.clone();
        if let Some(h_name) = &h.name
        {
            if check_not_const_rebind(h_name, h.span, ctx)
            {
                ctx.unassigned.remove(h_name);
                ctx.scopes.define(h_scope, Symbol::new(h_name, exc_t, SymbolKind::Let, h.span.line, h.span.col, false));
            }
        }
        let h_raw = ctx.with_facts_scope(h_scope, body_inv.clone(), |c| { check_block(&h.body, c, loader); save_flow(c) });
        let mut h_exit: FlowState = filter_flow_to_scope(h_raw, h_scope, &base.unassigned, ctx);
        if shadowed_outer
        {
            if let Some(h_name) = &h.name
            {
                h_exit.unassigned.insert(h_name.clone());
                h_exit.facts = drop_var_facts(&h_exit.facts, h_name);
            }
        }
        if !block_terminates_with_never(&h.body, &ctx.exhausted_matches, &ctx.expr_types)
        {
            any_reaches = true;
            hoist_scopes.push((h_scope, h.name.clone()));
            exit_un.extend(h_exit.unassigned);
            exit_facts = Some(match exit_facts
            {
                Some(prev) => join_facts(&prev, &h_exit.facts, ctx),
                None => h_exit.facts,
            });
        }
    }

    let mut final_facts = exit_facts.unwrap_or(body_inv);
    if !finalbody.is_empty()
    {
        let pre_fin_un: std::collections::HashSet<String> = exit_un.iter().cloned().collect();
        let fin_exit = run_branch(finalbody, final_facts.clone(), &pre_fin_un, &pre_fin_un, ctx, loader);
        final_facts = fin_exit.facts;
        exit_un = fin_exit.unassigned.into_iter().collect();
    }
    hoist_try_decls(&hoist_scopes, ctx);
    let _ = any_reaches;
    ctx.facts = final_facts;
    ctx.unassigned = exit_un.into_iter().collect();
}

/// Widen narrowed types and dict-key facts across a loop iteration (`#78`, `#100`).
pub(super) fn widen_loop_facts(entry: &NarrowFacts, body_exit: &NarrowFacts, written: &HashSet<String>, ctx: &CheckContext) -> (NarrowFacts, bool)
{
    let mut out = entry.clone();
    let mut changed = false;
    for (k, v_entry) in &entry.var_types
    {
        if !written.contains(k) { continue; }
        let sym_ty = ctx.scopes.lookup(ctx.scope, k).map(|s| s.ty.clone());
        let v_exit = body_exit.var_types.get(k).cloned().or(sym_ty);
        if let Some(ve) = v_exit
        {
            let joined = make_union(vec![v_entry.clone(), ve]);
            if joined != *v_entry { out.var_types.insert(k.clone(), joined); changed = true; }
        }
        else { out.var_types.remove(k); changed = true; }
    }
    for (d, keys) in &entry.dict_keys
    {
        let next: BTreeSet<String> = match body_exit.dict_keys.get(d)
        {
            Some(bk) => keys.intersection(bk).cloned().collect(),
            None => BTreeSet::new(),
        };
        if next.len() != keys.len() { changed = true; }
        if next.is_empty() { out.dict_keys.remove(d); } else { out.dict_keys.insert(d.clone(), next); }
    }
    (out, changed)
}

fn check_context_manager(ctx_t: &TType, expr: &Expr, is_async: bool, ctx: &mut CheckContext) -> TType
{
    let (enter_m, exit_m) = if is_async { ("__aenter__", "__aexit__") } else { ("__enter__", "__exit__") };
    match ctx_t
    {
        TType::Never => TType::Never,
        TType::Unknown => { ctx.expr_error(expr, "TY205", "Cannot use 'unknown' as a context manager without narrowing"); TType::Unknown }
        t if is_possibly_none(t) => { ctx.expr_error(expr, "TY206", format!("Cannot use possibly None '{}' as a context manager", format_type(t))); TType::Unknown }
        TType::Union(ms) => make_union(ms.iter().map(|m| check_context_manager(&resolve_type(m, &ctx.type_env), expr, is_async, ctx)).collect()),
        TType::Class(_) | TType::Interface(_) =>
        {
            let (_, methods) = collect_class_members(ctx_t, &ctx.type_env);
            if let (Some(em), true) = (methods.get(enter_m), methods.contains_key(exit_m))
            {
                let raw_ret = (*em.ret).clone();
                match (ctx_t, &raw_ret)
                {
                    (TType::Class(c), TType::TypeRef(r)) if r == &c.name => ctx_t.clone(),
                    _ => raw_ret,
                }
            }
            else
            {
                ctx.expr_error(expr, "TY204", format!("Type '{}' is not a valid context manager (missing {enter_m}/{exit_m})", format_type(ctx_t)));
                TType::Unknown
            }
        }
        other => { ctx.expr_error(expr, "TY204", format!("Type '{}' is not a context manager", format_type(other))); TType::Unknown }
    }
}

/// Check `with` / `async with` context manager protocols and target narrowing (`#72`, `#73`, `#122`).
pub(crate) fn check_with_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::With { items, body, is_async } = &stmt.kind else { return; };
    if *is_async && !ctx.in_async { ctx.span_error(stmt.span, "TY204", "'async with' outside async function"); }
    let base = save_flow(ctx);
    let with_scope = ctx.child_scope();
    let mut targets: Vec<&Expr> = Vec::new();
    let mut cm_types: Vec<TType> = Vec::new();
    let mut with_facts = base.facts.clone();
    for item in items
    {
        let ctx_t = resolve_type(&check_expr(&item.context, ctx, None), &ctx.type_env);
        let bind_t = check_context_manager(&ctx_t, &item.context, *is_async, ctx);
        let mut f_tmp = std::mem::take(&mut ctx.facts); crate::analysis::_call_inval_ext::invalidate_cm_hook(&ctx_t, if *is_async { "__aenter__" } else { "__enter__" }, &mut f_tmp, ctx); ctx.facts = f_tmp;
        with_facts = ctx.facts.clone();
        cm_types.push(ctx_t);
        if let Some(ref tgt) = item.target
        {
            targets.push(tgt);
            bind_target(tgt, &bind_t, &item.context, stmt.span.line, stmt.span.col, with_scope, &mut with_facts, ctx);
        }
    }
    let after_items = ctx.facts.clone();
    let body_exit = ctx.with_facts_scope(with_scope, with_facts, |c| { check_block(body, c, loader); save_flow(c) });
    let filtered = filter_flow_to_scope(body_exit, with_scope, &base.unassigned, ctx);
    ctx.unassigned = base.unassigned.union(&filtered.unassigned).cloned().collect();
    let mut out_facts = invalidate_mutations(body, &targets, &after_items);
    crate::analysis::_call_inval_ext::invalidate_stmt_facts(body, &mut out_facts, ctx);
    crate::analysis::_flow_merge::intersect_surviving_facts(&mut out_facts, &filtered.facts);
    for ct in &cm_types { crate::analysis::_call_inval_ext::invalidate_cm_hook(ct, if *is_async { "__aexit__" } else { "__exit__" }, &mut out_facts, ctx); }
    ctx.facts = out_facts;
}
