//! Control-flow statement checking (`if`, `while`, `for`, `try`) for Tython.

use std::collections::{BTreeSet, HashSet};

use crate::analysis::_builtin_calls::iter_elem_type;
use crate::analysis::builtins::resolve_type_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::{block_terminates, combine_facts, drop_var_facts, extract_narrowing};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{ClassType, TType};

/// Check `if`/`elif`/`else` branches and apply early-exit narrowing when one branch exits.
pub(crate) fn check_if_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::If { test, body, orelse } = &stmt.kind else { return; };
    check_expr(test, ctx, None);
    let (then_f, else_f) = extract_narrowing(
        test, &|n| ctx.lookup_var(n), &|e| resolve_type_expr(e, ctx), &ctx.type_env,
    );
    let base_facts = ctx.facts.clone();
    let cur_scope = ctx.scope;
    ctx.with_facts_scope(cur_scope, combine_facts(&base_facts, &then_f), |c| check_block(body, c, loader));
    if !orelse.is_empty()
    {
        ctx.with_facts_scope(cur_scope, combine_facts(&base_facts, &else_f), |c| check_block(orelse, c, loader));
    }
    let then_term = block_terminates(body, &ctx.exhausted_matches);
    let else_term = !orelse.is_empty() && block_terminates(orelse, &ctx.exhausted_matches);
    if then_term && !else_term
    {
        ctx.facts = combine_facts(&base_facts, &else_f);
        return;
    }
    if else_term && !then_term
    {
        ctx.facts = combine_facts(&base_facts, &then_f);
        return;
    }
    let mut facts = base_facts;
    let mut names = assigned_names(body);
    names.extend(assigned_names(orelse));
    for name in names { facts = drop_var_facts(&facts, &name); }
    ctx.facts = facts;
}

/// Check `while` loop test and body.
pub(crate) fn check_while_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::While { test, body } = &stmt.kind else { return; };
    check_expr(test, ctx, None);
    let (then_f, _) = extract_narrowing(
        test, &|n| ctx.lookup_var(n), &|e| resolve_type_expr(e, ctx), &ctx.type_env,
    );
    let base_facts = ctx.facts.clone();
    let cur_scope = ctx.scope;
    ctx.with_facts_scope(cur_scope, combine_facts(&base_facts, &then_f), |c| check_block(body, c, loader));
    let mut facts = base_facts;
    for name in assigned_names(body) { facts = drop_var_facts(&facts, &name); }
    ctx.facts = facts;
}

/// Check `for` loop iterable, bind loop target, and check body.
pub(crate) fn check_for_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::For { target, iter_expr, body } = &stmt.kind else { return; };
    let iter_t = check_expr(iter_expr, ctx, None);
    let elem_t = iter_elem_type(&iter_t, iter_expr, ctx);
    bind_loop_target(target, &elem_t, stmt.span.line, stmt.span.col, ctx);
    check_block(body, ctx, loader);
}

fn bind_loop_target(target: &Expr, elem_t: &TType, line: usize, col: usize, ctx: &mut CheckContext)
{
    match &target.kind
    {
        ExprKind::Name(id) => match ctx.scopes.lookup_local(ctx.scope, id).cloned()
        {
            None =>
            {
                ctx.scopes.define(ctx.scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false));
            }
            Some(sym) if sym.kind == SymbolKind::Const =>
            {
                ctx.error(line, col, "TY203", format!("Cannot use const variable '{id}' as loop target"));
            }
            Some(sym) if !is_assignable(elem_t, &sym.ty, &ctx.type_env) =>
            {
                ctx.error(line, col, "TY204", format!("Loop target '{id}' type mismatch"));
            }
            _ => {}
        },
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, .. } = res
            {
                if elems.len() == elts.len()
                {
                    for (sub, st) in elts.iter().zip(elems.iter()) { bind_loop_target(sub, st, line, col, ctx); }
                    return;
                }
            }
            for sub in elts { bind_loop_target(sub, &TType::Unknown, line, col, ctx); }
        }
        _ => {}
    }
}

/// Check `try`/`except`/`finally` blocks and forbid bare `except:` (`TY302`).
pub(crate) fn check_try_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::Try { body, handlers, finalbody } = &stmt.kind else { return; };
    check_block(body, ctx, loader);
    for h in handlers
    {
        let exc_t = if let Some(exc) = &h.exc_type
        {
            check_expr(exc, ctx, None)
        }
        else
        {
            ctx.span_error(h.span, "TY302", "Bare 'except:' is forbidden; specify exception type");
            TType::Class(ClassType
            {
                name: "Exception".to_string(),
                attrs: Vec::new(),
                methods: Vec::new(),
                bases: Vec::new(),
                type_params: Vec::new(),
                private_methods: BTreeSet::new(),
            })
        };
        let h_scope = ctx.child_scope();
        if let Some(h_name) = &h.name
        {
            ctx.scopes.define(h_scope, Symbol::new(h_name, exc_t, SymbolKind::Let, h.span.line, h.span.col, false));
        }
        let facts = ctx.facts.clone();
        ctx.with_facts_scope(h_scope, facts, |c| check_block(&h.body, c, loader));
    }
    if !finalbody.is_empty() { check_block(finalbody, ctx, loader); }
}

pub(crate) fn assigned_names(stmts: &[Stmt]) -> HashSet<String>
{
    let mut names = HashSet::new();
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(id), .. }, .. } => { names.insert(id.clone()); }
            StmtKind::If { body, orelse, .. } =>
            {
                names.extend(assigned_names(body));
                names.extend(assigned_names(orelse));
            }
            StmtKind::While { body, .. } => names.extend(assigned_names(body)),
            StmtKind::Match { cases, .. } => for c in cases { names.extend(assigned_names(&c.body)); },
            _ => {}
        }
    }
    names
}
