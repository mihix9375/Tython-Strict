//! Boolean condition narrowing extraction (`extract_narrowing`, `extract_narrowing_ctx`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::flow::facts::{combine_facts, empty_facts, NarrowFacts};
use crate::analysis::flow::narrow_cmp::{invalidate_expr_facts_opt, narrow_compare_parts};
use crate::analysis::flow::narrow_rules::narrow_isinstance;
use crate::syntax::ast::{BoolOpKind, Expr, ExprKind, UnaryOp};
use crate::types::subtyping::{narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::TType;

/// Compute `(then_facts, else_facts)` using full `CheckContext` invalidation precision.
pub fn extract_narrowing_ctx(test: &Expr, ctx: &CheckContext) -> (NarrowFacts, NarrowFacts)
{
    extract_narrowing_impl(
        test,
        &|n| ctx.lookup_var(n),
        &|n| ctx.flow.facts.is_excluded_int(n),
        &|e| crate::analysis::builtins::resolve_type_expr(e, ctx),
        &ctx.type_env,
        Some(ctx),
    )
}

/// Compute `(then_facts, else_facts)` implied by a boolean condition expression.
pub fn extract_narrowing(
    test: &Expr,
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
) -> (NarrowFacts, NarrowFacts)
{
    extract_narrowing_impl(test, lookup_var, &|_| false, resolve_cls, type_env, None)
}

fn extract_narrowing_impl(
    test: &Expr,
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    not_int: &dyn Fn(&str) -> bool,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
    ctx_opt: Option<&CheckContext>,
) -> (NarrowFacts, NarrowFacts)
{
    let mut invert = false;
    let mut cur = test;
    while let ExprKind::Unary { op: UnaryOp::Not, operand } = &cur.kind { invert = !invert; cur = operand; }
    let (t_f, e_f) = match &cur.kind
    {
        ExprKind::BoolOp { op, values } => narrow_boolop(*op, values, lookup_var, not_int, resolve_cls, type_env, ctx_opt),
        ExprKind::Name(id) | ExprKind::NamedExpr { target: id, .. } =>
        {
            let mut tf = empty_facts();
            if let Some(c) = lookup_var(id)
            {
                let cr = resolve_type(&c, type_env);
                let n = narrow_none(&cr, false);
                if n != cr { tf.set_var_type(id.clone(), n); }
            }
            (tf, empty_facts())
        }
        ExprKind::Call { .. } =>
        {
            let (pos, neg, neg_ni) = narrow_isinstance(cur, lookup_var, not_int, resolve_cls, type_env);
            if !pos.is_empty() || !neg.is_empty() || !neg_ni.is_empty()
            { (NarrowFacts::from_parts(pos, HashMap::new(), BTreeSet::new()), NarrowFacts::from_parts(neg, HashMap::new(), neg_ni)) }
            else { narrow_call_extra(cur, lookup_var, ctx_opt, type_env) }
        }
        ExprKind::Compare { .. } =>
        {
            let (tv, ev, td, ed) = narrow_compare_parts(cur, lookup_var, resolve_cls, type_env);
            (NarrowFacts::from_parts(tv, td, BTreeSet::new()), NarrowFacts::from_parts(ev, ed, BTreeSet::new()))
        }
        _ => (empty_facts(), empty_facts()),
    };
    if invert { (e_f, t_f) } else { (t_f, e_f) }
}

fn narrow_boolop(
    op: BoolOpKind,
    values: &[Expr],
    lookup_var: &dyn Fn(&str) -> Option<TType>,
    not_int: &dyn Fn(&str) -> bool,
    resolve_cls: &dyn Fn(&Expr) -> Option<TType>,
    type_env: &TypeEnv,
    ctx_opt: Option<&CheckContext>,
) -> (NarrowFacts, NarrowFacts)
{
    let (mut acc, is_and, mut or_thens) = (empty_facts(), op == BoolOpKind::And, Vec::new());
    for val in values
    {
        let (t_f, e_f) = extract_narrowing_impl(
            val,
            &|name| acc.var_type(name).cloned().or_else(|| lookup_var(name)),
            &|name| acc.is_excluded_int(name) || not_int(name),
            resolve_cls,
            type_env,
            ctx_opt,
        );
        if !is_and { or_thens.push(t_f.clone()); }
        acc = combine_facts(&acc, if is_and { &t_f } else { &e_f });
        invalidate_expr_facts_opt(val, &mut acc, ctx_opt);
    }
    if is_and { (acc, empty_facts()) } else { (NarrowFacts::join_or_branches(&or_thens), acc) }
}

fn narrow_call_extra(call: &Expr, lookup_var: &dyn Fn(&str) -> Option<TType>, ctx_opt: Option<&CheckContext>, env: &TypeEnv) -> (NarrowFacts, NarrowFacts)
{
    let ExprKind::Call { func, args, .. } = &call.kind else { return (empty_facts(), empty_facts()); };
    let Some(first) = args.first() else { return (empty_facts(), empty_facts()); };
    let Some(vname) = crate::analysis::flow::narrow_rules::extract_var_name(first) else { return (empty_facts(), empty_facts()); };
    let Some(cur) = lookup_var(vname) else { return (empty_facts(), empty_facts()); };
    let cur_r = resolve_type(&cur, env);
    if matches!(&func.kind, ExprKind::Name(n) if n == "callable") && args.len() == 1
    {
        let is_call = |m: &TType| matches!(resolve_type(m, env), TType::Func(_) | TType::Type(_)) || crate::types::protocols::callable_sig(m, env).is_some();
        let ms = crate::types::query::flatten_union(&cur_r);
        let pos = crate::types::typesys::make_union(ms.iter().filter(|m| is_call(m)).cloned().collect());
        let neg = crate::types::typesys::make_union(ms.iter().filter(|m| !is_call(m)).cloned().collect());
        let mut tf = empty_facts(); let mut ef = empty_facts();
        if pos != cur_r && !matches!(pos, TType::Never) { tf.set_var_type(vname.to_string(), pos); }
        if neg != cur_r && !matches!(neg, TType::Never) { ef.set_var_type(vname.to_string(), neg); }
        return (tf, ef);
    }
    let fn_t = match &func.kind
    {
        ExprKind::Name(n) => lookup_var(n).map(|t| resolve_type(&t, env)),
        _ => ctx_opt.and_then(|c| c.expr_types.get(&func.id).cloned()).map(|t| resolve_type(&t, env)),
    };
    if let Some(TType::Func(f)) = fn_t
    {
        match resolve_type(&f.ret, env)
        {
            TType::TypeGuard(t) => { let mut tf = empty_facts(); tf.set_var_type(vname.to_string(), *t); return (tf, empty_facts()); }
            TType::TypeIs(t) =>
            {
                let (mut tf, mut ef) = (empty_facts(), empty_facts());
                tf.set_var_type(vname.to_string(), crate::analysis::flow::narrow_rules::filter_type(&cur_r, &t, env, true));
                ef.set_var_type(vname.to_string(), crate::analysis::flow::narrow_rules::filter_type(&cur_r, &t, env, false));
                return (tf, ef);
            }
            _ => {}
        }
    }
    (empty_facts(), empty_facts())
}
