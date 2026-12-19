//! Branch declaration hoisting (`#159`) and nested `nonlocal` write tracking (`#158`).

use std::collections::HashSet;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::scope::{ScopeId, Symbol, SymbolKind};
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::typesys::make_union;

/// Hoist variables/classes/imports defined in all surviving branches into `ctx.scope` (`#159`, `#198`).
pub(super) fn hoist_if_decls(
    then_scope: ScopeId, else_scope: Option<ScopeId>, then_t: bool, else_t: bool, ctx: &mut CheckContext,
)
{
    if !then_t && !else_t && else_scope.is_none() { return; }
    let mut surviving = Vec::new();
    if !then_t { surviving.push(then_scope); }
    if !else_t { if let Some(es) = else_scope { surviving.push(es); } }
    hoist_common_decls(&surviving, ctx);
}

/// Hoist symbols (e.g. `import ... as T`) defined in all surviving `try`/`except` scopes (`#198`).
pub(super) fn hoist_try_decls(scopes: &[ScopeId], ctx: &mut CheckContext) { hoist_common_decls(scopes, ctx); }

fn hoist_common_decls(scopes: &[ScopeId], ctx: &mut CheckContext)
{
    let Some((&first, rest)) = scopes.split_first() else { return; };
    let Some(first_syms) = ctx.scopes.symbols(first) else { return; };
    let to_hoist: Vec<Symbol> = first_syms.iter().filter_map(|(name, fs)|
    {
        let mut syms = vec![fs];
        for &sc in rest { syms.push(ctx.scopes.symbols(sc)?.get(name)?); }
        let kind = if syms.iter().all(|s| s.kind == fs.kind) { fs.kind } else if syms.iter().all(|s| s.kind == SymbolKind::Const) { SymbolKind::Const } else { SymbolKind::Let };
        let ty = make_union(syms.iter().map(|s| s.ty.clone()).collect());
        let is_priv = syms.iter().any(|s| s.is_private);
        Some(Symbol::new(name, ty, kind, fs.line, fs.col, is_priv))
    }).collect();
    for sym in to_hoist
    {
        if !ctx.in_func { ctx.runtime_defined.insert(sym.name.clone()); }
        if matches!(sym.kind, SymbolKind::Class) { if let crate::types::typesys::TType::Type(inner) = &sym.ty { ctx.type_env.insert(sym.name.clone(), (**inner).clone()); } else { ctx.type_env.insert(sym.name.clone(), sym.ty.clone()); } }
        else if matches!(sym.kind, SymbolKind::Import | SymbolKind::TypeAlias) && matches!(sym.ty, crate::types::typesys::TType::Module(_)) { ctx.type_env.insert(sym.name.clone(), sym.ty.clone()); }
        ctx.scopes.redefine(ctx.scope, sym);
    }
}

/// Pre-bind top-level `VarDecl`s declared in both branches of an `if`/`else` (`#159`).
pub(super) fn prebind_if_vars(
    stmts: &[Stmt], scopes: &mut crate::analysis::scope::ScopeTable, root: ScopeId,
    env: &crate::types::subtyping::TypeEnv, diags: &mut Vec<crate::diagnostics::Diagnostic>, filename: &str,
)
{
    let empty_tp = std::collections::BTreeSet::new();
    for s in stmts
    {
        let StmtKind::If { body, orelse, .. } = &s.kind else { continue; };
        if orelse.is_empty() { continue; }
        let (mut tv, mut ev) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        collect_branch_vars(body, &mut tv);
        collect_branch_vars(orelse, &mut ev);
        for (name, ts) in tv
        {
            let Some(es) = ev.get(name) else { continue; };
            if scopes.lookup_local(root, name).is_some() { continue; }
            let (StmtKind::VarDecl { kind: tk, type_ann: ta, is_private: tp, .. }, StmtKind::VarDecl { kind: ek, type_ann: ea, is_private: ep, .. }) = (&ts.kind, &es.kind) else { continue; };
            let tt = ta.as_ref().map(|a| crate::analysis::type_resolve::resolve_type_node(a, env, diags, filename, &empty_tp, None)).unwrap_or(crate::types::typesys::TType::Unknown);
            let et = ea.as_ref().map(|a| crate::analysis::type_resolve::resolve_type_node(a, env, diags, filename, &empty_tp, None)).unwrap_or(crate::types::typesys::TType::Unknown);
            let sk = if *tk == crate::syntax::ast::VarKind::Const && *ek == crate::syntax::ast::VarKind::Const { SymbolKind::Const } else { SymbolKind::Let };
            scopes.define(root, Symbol::new(name, make_union(vec![tt, et]), sk, ts.span.line, ts.span.col, *tp || *ep));
        }
    }
}

fn collect_branch_vars<'a>(stmts: &'a [Stmt], out: &mut std::collections::HashMap<&'a str, &'a Stmt>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { name, .. } => { out.entry(name.as_str()).or_insert(s); }
            StmtKind::If { body, orelse, .. } =>
            {
                let (mut t, mut e) = (std::collections::HashMap::new(), std::collections::HashMap::new());
                collect_branch_vars(body, &mut t);
                collect_branch_vars(orelse, &mut e);
                for (k, st) in t { if e.contains_key(k) { out.entry(k).or_insert(st); } }
            }
            _ => {}
        }
    }
}

/// Bind `for` or `with` target variables (honoring fn-scope shadowing `#98`, drop stale facts `#73`, check sub/attr `#80`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bind_target(
    target: &Expr, elem_t: &crate::types::typesys::TType, val_expr: &Expr, line: usize, col: usize,
    dst_scope: ScopeId, facts: &mut crate::analysis::narrowing::NarrowFacts, ctx: &mut CheckContext,
)
{
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            let existing = if ctx.in_func && !ctx.fn_explicit_outer.contains(id) { ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, id).cloned() }
            else { ctx.scopes.lookup(ctx.scope, id).cloned() };
            match existing
            {
                None => { ctx.scopes.define(dst_scope, Symbol::new(id, elem_t.clone(), SymbolKind::Let, line, col, false)); }
                Some(sym) => if crate::analysis::_scope_checks::check_not_const_rebind(id, target.span, ctx)
                {
                    if !crate::types::subtyping::is_assignable(elem_t, &sym.ty, &ctx.type_env) { ctx.error(line, col, "TY204", format!("Target '{id}' type mismatch")); }
                    *facts = crate::analysis::narrowing::drop_var_facts(facts, id);
                    if let Some(nt) = crate::analysis::_flow_merge::narrow_assigned_type(&sym.ty, elem_t, &ctx.type_env) { facts.var_types.insert(id.clone(), nt); }
                    ctx.unassigned.remove(id); ctx.record_loop_write(id);
                },
            }
        }
        ExprKind::Subscript { .. } | ExprKind::Attribute { .. } => crate::analysis::_assign_check::assign_target_val(target, elem_t, val_expr, target.span, ctx),
        ExprKind::Starred(inner) => bind_target(inner, &crate::types::typesys::TType::List(Box::new(elem_t.clone())), val_expr, line, col, dst_scope, facts, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = crate::types::subtyping::resolve_type(elem_t, &ctx.type_env);
            if let crate::types::typesys::TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len() { for (sub, st) in elts.iter().zip(elems.iter()) { bind_target(sub, st, val_expr, line, col, dst_scope, facts, ctx); } return; }
            }
            let u = match &res { crate::types::typesys::TType::List(e) | crate::types::typesys::TType::Set(e) | crate::types::typesys::TType::Sequence(e) | crate::types::typesys::TType::Iterable(e) | crate::types::typesys::TType::Iterator(e) => (**e).clone(), crate::types::typesys::TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()), _ => crate::types::typesys::TType::Unknown };
            for sub in elts { bind_target(sub, &u, val_expr, line, col, dst_scope, facts, ctx); }
        }
        _ => {}
    }
}

/// Collect variables declared `nonlocal` inside a nested function and mutated there (`#158`).
pub(crate) fn collect_nonlocal_writes(stmts: &[Stmt]) -> HashSet<String>
{
    let (mut decls, mut writes) = (HashSet::new(), HashSet::new());
    scan_nonlocal_decls(stmts, &mut decls);
    if decls.is_empty() { return writes; }
    scan_writes(stmts, &decls, &mut writes);
    writes
}

fn scan_nonlocal_decls(stmts: &[Stmt], out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Nonlocal(ns) => out.extend(ns.iter().cloned()),
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } => { scan_nonlocal_decls(body, out); scan_nonlocal_decls(orelse, out); }
            StmtKind::With { body, .. } => scan_nonlocal_decls(body, out),
            StmtKind::Try { body, handlers, orelse, finalbody } => { scan_nonlocal_decls(body, out); scan_nonlocal_decls(orelse, out); scan_nonlocal_decls(finalbody, out); for h in handlers { scan_nonlocal_decls(&h.body, out); } }
            StmtKind::Match { cases, .. } => for c in cases { scan_nonlocal_decls(&c.body, out); },
            _ => {}
        }
    }
}

fn record_target_name(t: &Expr, decls: &HashSet<String>, out: &mut HashSet<String>)
{
    match &t.kind
    {
        ExprKind::Name(n) if decls.contains(n) => { out.insert(n.clone()); }
        ExprKind::Tuple(es) | ExprKind::List(es) => for e in es { record_target_name(e, decls, out); },
        ExprKind::Starred(i) => record_target_name(i, decls, out),
        _ => {}
    }
}

fn scan_writes(stmts: &[Stmt], decls: &HashSet<String>, out: &mut HashSet<String>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::Assign { target, .. } => record_target_name(target, decls, out),
            StmtKind::AssignChain { targets, .. } => for t in targets { record_target_name(t, decls, out); },
            StmtKind::Del { targets } => for t in targets { record_target_name(t, decls, out); },
            StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } =>
                { scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::For { target, body, orelse, .. } =>
                { record_target_name(target, decls, out); scan_writes(body, decls, out); scan_writes(orelse, decls, out); }
            StmtKind::With { body, .. } => scan_writes(body, decls, out),
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                scan_writes(body, decls, out); scan_writes(orelse, decls, out); scan_writes(finalbody, decls, out);
                for h in handlers { scan_writes(&h.body, decls, out); }
            }
            StmtKind::Match { cases, .. } => for c in cases { scan_writes(&c.body, decls, out); },
            _ => {}
        }
    }
}
