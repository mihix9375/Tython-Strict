//! Type checking and exhaustiveness analysis for Tython `match` / `case` statements.

pub(crate) mod class;
pub(crate) mod dispatch;
pub(crate) mod mapping;
pub(crate) mod sequence;
pub(crate) mod types;

use crate::analysis::ast_walk::collect_pattern_names;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::runtime_checks::check_truthy;
use crate::analysis::flow::{filter_flow_to_scope, join_flow, narrow_assigned_type, save_flow, FlowState};
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates_with_never, combine_facts, extract_narrowing_ctx};
use crate::analysis::pattern_match::dispatch::{analyze_pattern, covers_all_int, strip_covered_int};
use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::check_block;
use crate::syntax::ast::{ExprKind, Pattern, PatternKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::TType;

fn pattern_rebinds_subpart(pat: &Pattern, var: &str) -> bool
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern: Some(p), .. } => pattern_rebinds_subpart(p, var),
        PatternKind::MatchOr(ps) => ps.iter().any(|p| pattern_rebinds_subpart(p, var)),
        PatternKind::MatchSequence(_) | PatternKind::MatchMapping { .. }
        | PatternKind::MatchClass { .. } | PatternKind::MatchStar(_) =>
        {
            let mut names = std::collections::HashSet::new();
            collect_pattern_names(pat, &mut names);
            names.contains(var)
        }
        _ => false,
    }
}

/// Check a `StmtKind::Match`, narrow subject and bindings, join branch facts, and verify `TY210`.
pub(crate) fn check_match_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Match { subject, cases } = &stmt.kind else { return; };
    let raw_subj = check_expr(subject, ctx, None);
    let mut remaining = resolve_type(&raw_subj, &ctx.type_env);
    let mut subj_name = match &subject.kind { ExprKind::Name(id) | ExprKind::NamedExpr { target: id, .. } => Some(id.clone()), _ => None };
    let mut cur_flow = save_flow(ctx);
    let mut non_term_flows: Vec<FlowState> = Vec::new();
    let mut int_cov = false;
    let mut enum_cov = std::collections::HashMap::new();

    for case in cases
    {
        ctx.flow = cur_flow.clone();
        if let Some(ref sn) = subj_name { ctx.flow.facts.mark_clean(sn.clone()); }
        let res = analyze_pattern(&case.pattern, &remaining, ctx);
        let pat_clean = subj_name.as_deref().is_none_or(|sn| ctx.flow.facts.take_clean(sn));
        cur_flow = save_flow(ctx);
        if !pat_clean { subj_name = None; }

        let case_scope = ctx.child_scope();
        let (mut arm_unassigned, mut arm_aliases, mut arm_facts) =
            (cur_flow.unassigned.clone(), cur_flow.fn_aliases.clone(), cur_flow.facts.clone());
        let rebinds_subj = subj_name.as_deref().is_some_and(|sn| pattern_rebinds_subpart(&case.pattern, sn));
        if let Some(ref sname) = subj_name
        {
            if !rebinds_subj
            {
                if !matches!(res.matched, TType::Never) { arm_facts.set_var_type(sname.clone(), res.matched.clone()); }
                if !res.dict_keys.is_empty() { arm_facts.extend_dict_keys(sname.clone(), res.dict_keys.iter().cloned()); }
                if int_cov { arm_facts.add_excluded_int(sname.clone()); }
            }
        }
        for (b_name, b_type) in &res.bindings
        {
            let existing = if ctx.in_func && !ctx.fn_explicit_outer.contains(b_name)
                { ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, b_name).cloned() }
                else { ctx.scopes.lookup(ctx.scope, b_name).cloned() };
            if !check_not_const_rebind(b_name, case.pattern.span, ctx) { continue; }
            if let Some(sym) = existing
            {
                if !is_assignable(b_type, &sym.ty, &ctx.type_env)
                {
                    ctx.span_error(case.pattern.span, "TY204", format!("Cannot assign '{}' to '{b_name}' ({})", format_type(b_type), format_type(&sym.ty)));
                }
                arm_unassigned.remove(b_name); arm_aliases.remove(b_name);
                arm_facts.invalidate_var(b_name);
                if let Some(nt) = narrow_assigned_type(&sym.ty, b_type, &ctx.type_env) { arm_facts.set_var_type(b_name.clone(), nt); }
                ctx.record_loop_write(b_name);
            }
            else
            {
                arm_unassigned.remove(b_name);
                ctx.scopes.define(case_scope, Symbol::new(b_name, b_type.clone(), SymbolKind::Let, case.span.line, case.span.col, false));
            }
        }

        ctx.flow.unassigned = arm_unassigned; ctx.flow.fn_aliases = arm_aliases;
        let watched = subj_name.clone();
        let (post_guard_opt, arm_exit) = ctx.with_facts_scope(case_scope, arm_facts, |c|
        {
            let pg = if let Some(guard) = &case.guard
            {
                if let Some(ref sn) = watched { c.flow.facts.mark_clean(sn.clone()); }
                let gt = check_expr(guard, c, None);
                check_truthy(&gt, guard, c);
                let g_clean = watched.as_deref().is_none_or(|sn| c.flow.facts.take_clean(sn));
                let snap = save_flow(c);
                let (tf, _) = extract_narrowing_ctx(guard, c);
                c.flow.facts = combine_facts(&c.flow.facts, &tf);
                Some((snap, g_clean))
            }
            else { None };
            check_block(&case.body, c, loader);
            (pg, save_flow(c))
        });
        if !block_terminates_with_never(&case.body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with)
        {
            non_term_flows.push(filter_flow_to_scope(arm_exit, case_scope, &cur_flow.unassigned, ctx));
        }
        if let Some((pg_raw, g_clean)) = post_guard_opt
        {
            let mut pg = filter_flow_to_scope(pg_raw, case_scope, &cur_flow.unassigned, ctx);
            if !g_clean || rebinds_subj
            {
                subj_name = None;
            }
            else if let Some(ref sname) = subj_name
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
            remaining = crate::analysis::decls::legacy_bind::record_enum_coverage(&case.pattern, ctx, &mut enum_cov, res.remaining);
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
