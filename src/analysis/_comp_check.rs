//! Comprehension checking (list, set, generator, dict comprehensions) for Tython.

use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::{combine_facts, extract_narrowing, NarrowFacts};
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::syntax::ast::{Comprehension, Expr, ExprKind};
use crate::types::typesys::TType;

fn bind_comp_gens(gens: &[Comprehension], ctx: &mut CheckContext) -> (ScopeId, NarrowFacts)
{
    let prev_scope = ctx.scope;
    let prev_facts = ctx.facts.clone();
    let comp_scope = ctx.child_scope();
    ctx.scope = comp_scope;
    for gen in gens
    {
        let iter_t = check_expr(&gen.iter, ctx, None);
        let elem_t = iter_elem_type(&iter_t, &gen.iter, ctx);
        bind_comp_target(&gen.target, &elem_t, ctx);
        for cond in &gen.ifs
        {
            check_expr(cond, ctx, None);
            let (t_f, _) = extract_narrowing(
                cond,
                &|n| ctx.lookup_var(n),
                &|e| resolve_type_expr(e, ctx),
                &ctx.type_env,
            );
            ctx.facts = combine_facts(&ctx.facts, &t_f);
        }
    }
    (prev_scope, prev_facts)
}

fn bind_comp_target(target: &Expr, elem_t: &TType, ctx: &mut CheckContext)
{
    let (line, col) = (target.span.line, target.span.col);
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            ctx.scopes.redefine(ctx.scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false));
        }
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            if let TType::Tuple { elems, .. } = elem_t
            {
                if elems.len() == elts.len()
                {
                    for (sub, st) in elts.iter().zip(elems.iter()) { bind_comp_target(sub, st, ctx); }
                    return;
                }
            }
            for sub in elts { bind_comp_target(sub, &TType::Unknown, ctx); }
        }
        _ => {}
    }
}

/// Check list, set, and generator comprehension expressions.
pub(crate) fn check_comp(
    elt: &Expr,
    gens: &[Comprehension],
    is_set: bool,
    ctx: &mut CheckContext,
) -> TType
{
    let (prev_scope, prev_facts) = bind_comp_gens(gens, ctx);
    let elt_t = check_expr(elt, ctx, None);
    ctx.scope = prev_scope;
    ctx.facts = prev_facts;
    if is_set { TType::Set(Box::new(elt_t)) } else { TType::List(Box::new(elt_t)) }
}

/// Check dictionary comprehension expressions.
pub(crate) fn check_dict_comp(
    key: &Expr,
    val: &Expr,
    gens: &[Comprehension],
    ctx: &mut CheckContext,
) -> TType
{
    let (prev_scope, prev_facts) = bind_comp_gens(gens, ctx);
    let kt = check_expr(key, ctx, None);
    let vt = check_expr(val, ctx, None);
    ctx.scope = prev_scope;
    ctx.facts = prev_facts;
    TType::Dict(Box::new(kt), Box::new(vt))
}
