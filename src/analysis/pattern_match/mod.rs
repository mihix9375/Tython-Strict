//! Type checking and exhaustiveness analysis for Tython `match` / `case` statements.

pub(crate) mod class;
pub(crate) mod dispatch;
pub(crate) mod mapping;
pub(crate) mod sequence;
pub(crate) mod types;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::flow::{filter_flow_to_scope, join_flow, save_flow, FlowState};
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, combine_facts, extract_narrowing_ctx};
use crate::analysis::pattern_match::dispatch::{analyze_pattern, covers_all_int, strip_covered_int};
use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::check_block;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Check a `StmtKind::Match`, narrow subject and bindings, join branch facts, and verify `TY210`.
pub(crate) fn check_match_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Match { subject, cases } = &stmt.kind else { return; };
    let raw_subj = check_expr(subject, ctx, None);
    let mut remaining = resolve_type(&raw_subj, &ctx.type_env);
    let subj_name = match &subject.kind { ExprKind::Name(id) => Some(id.clone()), _ => None };
    let base_flow = save_flow(ctx);
    let mut cur_flow = base_flow.clone();
    let mut non_term_flows: Vec<FlowState> = Vec::new();
    let mut int_cov = false;

    for case in cases
    {
        let res = analyze_pattern(&case.pattern, &remaining, ctx);
        let case_scope = ctx.child_scope();
        let mut arm_unassigned = cur_flow.unassigned.clone();
        for (b_name, b_type) in &res.bindings
        {
            if check_not_const_rebind(b_name, case.pattern.span, ctx)
            {
                arm_unassigned.remove(b_name);
                ctx.scopes.define(case_scope, Symbol::new(b_name, b_type.clone(), SymbolKind::Let, case.span.line, case.span.col, false));
            }
        }
        let mut arm_facts = cur_flow.facts.clone();
        if let Some(ref sname) = subj_name
        {
            if !matches!(res.matched, TType::Never) { arm_facts.set_var_type(sname.clone(), res.matched.clone()); }
            if !res.dict_keys.is_empty() { arm_facts.extend_dict_keys(sname.clone(), res.dict_keys.iter().cloned()); }
            if int_cov { arm_facts.add_excluded_int(sname.clone()); }
        }
        ctx.flow.unassigned = arm_unassigned;
        ctx.flow.fn_aliases = cur_flow.fn_aliases.clone();
        let (post_guard_opt, arm_exit) = ctx.with_facts_scope(case_scope, arm_facts, |c|
        {
            let pg = if let Some(guard) = &case.guard
            {
                check_expr(guard, c, None);
                let snap = save_flow(c);
                let (tf, _) = extract_narrowing_ctx(guard, c);
                c.flow.facts = combine_facts(&c.flow.facts, &tf);
                Some(snap)
            }
            else { None };
            check_block(&case.body, c, loader);
            (pg, save_flow(c))
        });
        let arm_term = block_terminates_with_never(&case.body, &ctx.exhausted_matches, &ctx.expr_types);
        if !arm_term
        {
            non_term_flows.push(filter_flow_to_scope(arm_exit, case_scope, &cur_flow.unassigned, ctx));
        }
        if let Some(pg_raw) = post_guard_opt
        {
            let mut pg = filter_flow_to_scope(pg_raw, case_scope, &cur_flow.unassigned, ctx);
            if let Some(ref sname) = subj_name
            {
                if !matches!(res.matched, TType::Never) && pg.facts.var_type(sname) == Some(&res.matched)
                {
                    match cur_flow.facts.var_type(sname)
                    {
                        Some(prev) => pg.facts.set_var_type(sname.clone(), prev.clone()),
                        None => pg.facts.remove_var_type(sname),
                    }
                }
                for k in &res.dict_keys { if !cur_flow.facts.has_dict_key(sname, k) { pg.facts.remove_dict_key(sname, k); } }
                if int_cov && !cur_flow.facts.is_excluded_int(sname) { pg.facts.remove_excluded_int(sname); }
            }
            cur_flow = join_flow(&cur_flow, &pg, ctx);
        }
        if case.guard.is_none()
        {
            if covers_all_int(&case.pattern, ctx) { int_cov = true; }
            remaining = res.remaining;
            if int_cov { remaining = strip_covered_int(remaining, &ctx.type_env); }
        }
    }

    let exhausted = matches!(remaining, TType::Never);
    if !exhausted
    {
        ctx.span_error(stmt.span, "TY210", format!("Non-exhaustive match; unhandled type: {}", format_type(&remaining)));
        let mut fall = cur_flow.clone();
        if let Some(ref sname) = subj_name
        {
            fall.facts.set_var_type(sname.clone(), remaining);
            if int_cov { fall.facts.add_excluded_int(sname.clone()); }
        }
        non_term_flows.push(fall);
    }
    else { ctx.exhausted_matches.insert(stmt.id); }

    ctx.flow = if let Some((first, rest)) = non_term_flows.split_first()
    {
        rest.iter().fold(first.clone(), |acc, f| join_flow(&acc, f, ctx))
    }
    else { cur_flow };
}
