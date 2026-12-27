//! Post-hoc expression and statement block invalidation driven by `ast_walk` and `effects::catalog`.

use std::collections::HashSet;

use crate::analysis::ast_walk::{for_each_expr_child, for_each_stmt_block, for_each_stmt_expr, target_has_subscript};
use crate::analysis::builtins::BUILTIN_DECORATORS;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::effects::call_inval::{call_may_mutate_dict_env, invalidate_call_vars, is_key_preserving_env};
use crate::analysis::effects::catalog::{visit_expr_implicit_dunders, visit_stmt_implicit_dunders};
use crate::analysis::effects::invalidate::{invalidate_dunders_inner, invalidate_member_on_facts, EffectEnv};
use crate::analysis::effects::type_walk::visit_nested_nominal;
use crate::analysis::flow::NarrowFacts;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};

/// Post-hoc expression invalidation driven by `ast_walk` + `effects::catalog`.
pub(crate) fn invalidate_expr_effects(root: &Expr, facts: &mut NarrowFacts, ctx: &CheckContext)
{
    let env = EffectEnv::from_ctx(ctx);
    let (mut vars, mut dicts) = (HashSet::new(), HashSet::new());
    crate::analysis::flow::state::walk_expr_mutations(root, &mut vars, &mut dicts, true);
    for v in &vars { facts.invalidate_var(v); }
    for d in &dicts { facts.remove_dict(d); }
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Call { func, args, keywords } if !is_key_preserving_env(func, args, keywords, &env) =>
            {
                facts.retain_dicts(|d| !call_may_mutate_dict_env(func, args, keywords, d, &env));
                invalidate_call_vars(func, args, keywords, facts, &ctx.flow.fn_aliases, &env);
            }
            ExprKind::Attribute { value, attr } => if let Some(rt) = env.expr_types.get(&value.id)
            {
                visit_nested_nominal(rt, env.type_env, 0, &mut |nom|
                {
                    if collect_class_bundle(nom, env.type_env).properties.contains_key(attr)
                    {
                        invalidate_member_on_facts(nom, attr, facts, &env);
                    }
                    false
                });
            },
            _ =>
            {
                visit_expr_implicit_dunders(cur, &|n| env.scopes.lookup(env.scope, n).is_some(), &mut |sub, ds, nested|
                {
                    if let Some(st) = env.expr_types.get(&sub.id) { invalidate_dunders_inner(st, ds, nested, facts, &env); }
                    false
                });
            }
        }
        for_each_expr_child(cur, false, &mut |c| stack.push(c));
    }
}

/// Post-hoc statement block invalidation driven by `ast_walk` + `effects::catalog`.
pub(crate) fn invalidate_stmt_effects(stmts: &[Stmt], facts: &mut NarrowFacts, ctx: &CheckContext)
{
    let env = EffectEnv::from_ctx(ctx);
    for s in stmts
    {
        if matches!(&s.kind, StmtKind::Del { targets } if targets.iter().any(target_has_subscript)) { facts.clear_dict_keys(); }
        visit_stmt_implicit_dunders(s, &mut |sub, ds, nested|
        {
            if let Some(st) = env.expr_types.get(&sub.id) { invalidate_dunders_inner(st, ds, nested, facts, &env); }
            false
        });
        if let StmtKind::FuncDef { decorators, .. } | StmtKind::ClassDef { decorators, .. } = &s.kind
        {
            for d in decorators
            {
                if !matches!(&d.kind, ExprKind::Name(n) if BUILTIN_DECORATORS.contains(&n.as_str()))
                {
                    facts.retain_dicts(|dk| !call_may_mutate_dict_env(d, &[], &[], dk, &env));
                    invalidate_call_vars(d, &[], &[], facts, &ctx.flow.fn_aliases, &env);
                }
            }
        }
        for_each_stmt_expr(s, &mut |e| invalidate_expr_effects(e, facts, ctx));
        for_each_stmt_block(s, false, &mut |blk| invalidate_stmt_effects(blk, facts, ctx));
    }
}
