//! Type checking and exhaustiveness analysis for Tython `match` / `case` statements.

use std::collections::HashSet;

use crate::analysis::_ctrl_check::assigned_names;
use crate::analysis::_match_patterns::analyze_pattern;
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{combine_facts, drop_var_facts, extract_narrowing};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::TType;

/// Check a `StmtKind::Match`, narrow subject and bindings, and verify exhaustiveness (`TY210`).
pub(crate) fn check_match_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Match { subject, cases } = &stmt.kind else { return; };
    let raw_subj = check_expr(subject, ctx, None);
    let subj_t = resolve_type(&raw_subj, &ctx.type_env);
    let mut remaining = subj_t;
    let subj_name = match &subject.kind
    {
        ExprKind::Name(id) => Some(id.clone()),
        _ => None,
    };
    let mut assigned: HashSet<String> = HashSet::new();
    let base_facts = ctx.facts.clone();

    for case in cases
    {
        let res = analyze_pattern(&case.pattern, &remaining, ctx);
        let case_scope = ctx.child_scope();
        for (b_name, b_type) in &res.bindings
        {
            ctx.scopes.define(
                case_scope,
                Symbol::new(b_name, b_type.clone(), SymbolKind::Let, case.span.line, case.span.col, false),
            );
        }
        let mut facts = base_facts.clone();
        if let Some(ref sname) = subj_name
        {
            facts.var_types.insert(sname.clone(), res.matched.clone());
            if !res.dict_keys.is_empty()
            {
                facts.dict_keys.entry(sname.clone()).or_default().extend(res.dict_keys.iter().cloned());
            }
        }
        ctx.with_facts_scope(case_scope, facts, |c|
        {
            if let Some(guard) = &case.guard
            {
                check_expr(guard, c, None);
                let (then_f, _) = extract_narrowing(
                    guard, &|n| c.lookup_var(n), &|e| resolve_type_expr(e, c), &c.type_env,
                );
                c.facts = combine_facts(&c.facts, &then_f);
            }
            check_block(&case.body, c, loader);
        });
        if case.guard.is_none() { remaining = res.remaining; }
        assigned.extend(assigned_names(&case.body));
    }

    if !matches!(remaining, TType::Never)
    {
        ctx.span_error(stmt.span, "TY210", format!("Non-exhaustive match; unhandled type: {}", format_type(&remaining)));
    }
    else
    {
        ctx.exhausted_matches.insert(stmt.id);
    }

    let mut next_facts = base_facts;
    for name in assigned { next_facts = drop_var_facts(&next_facts, &name); }
    ctx.facts = next_facts;
}
