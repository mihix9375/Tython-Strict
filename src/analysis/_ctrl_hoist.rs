//! Branch declaration hoisting (`#159`) and nested `nonlocal` write tracking (`#158`).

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
    if !then_t { surviving.push((then_scope, None)); }
    if !else_t { if let Some(es) = else_scope { surviving.push((es, None)); } }
    hoist_common_decls(&surviving, ctx);
}

/// Hoist symbols (e.g. `import ... as T`) defined in all surviving `try`/`except` scopes, excluding `except as` names (`#198`, `#228`).
pub(super) fn hoist_try_decls(scopes: &[(ScopeId, Option<String>)], ctx: &mut CheckContext) { hoist_common_decls(scopes, ctx); }

fn hoist_common_decls(scopes: &[(ScopeId, Option<String>)], ctx: &mut CheckContext)
{
    let Some(((first, first_ex), rest)) = scopes.split_first() else { return; };
    let Some(first_syms) = ctx.scopes.symbols(*first) else { return; };
    let to_hoist: Vec<Symbol> = first_syms.iter().filter_map(|(name, fs)|
    {
        if first_ex.as_deref() == Some(name.as_str()) { return None; }
        let mut syms = vec![fs];
        for (sc, ex) in rest
        {
            if ex.as_deref() == Some(name.as_str()) { return None; }
            syms.push(ctx.scopes.symbols(*sc)?.get(name)?);
        }
        let kind = if syms.iter().all(|s| s.kind == fs.kind) { fs.kind } else if syms.iter().all(|s| s.kind == SymbolKind::Const) { SymbolKind::Const } else { SymbolKind::Let };
        let ty = make_union(syms.iter().map(|s| s.ty.clone()).collect());
        let is_priv = syms.iter().any(|s| s.is_private);
        Some(Symbol::new(name, ty, kind, fs.line, fs.col, is_priv))
    }).collect();
    for sym in to_hoist
    {
        if !ctx.in_func { ctx.runtime_defined.insert(sym.name.clone()); }
        if matches!(sym.kind, SymbolKind::Class)
        {
            let unwrapped = match &sym.ty
            {
                crate::types::typesys::TType::Type(inner) => (**inner).clone(),
                crate::types::typesys::TType::Union(ms) if ms.iter().all(|m| matches!(m, crate::types::typesys::TType::Type(_))) =>
                    make_union(ms.iter().filter_map(|m| if let crate::types::typesys::TType::Type(i) = m { Some((**i).clone()) } else { None }).collect()),
                other => other.clone(),
            };
            ctx.type_env.insert(sym.name.clone(), unwrapped);
        }
        else if matches!(sym.kind, SymbolKind::Import | SymbolKind::TypeAlias) && matches!(sym.ty, crate::types::typesys::TType::Module(_)) { ctx.type_env.insert(sym.name.clone(), sym.ty.clone()); }
        ctx.scopes.redefine(ctx.scope, sym);
    }
}

/// Pre-bind top-level `VarDecl`s and `ClassDef`s declared in both branches of an `if`/`else` (`#159`, `#238`).
pub(super) fn prebind_if_vars(
    stmts: &[Stmt], scopes: &mut crate::analysis::scope::ScopeTable, root: ScopeId,
    env: &mut crate::types::subtyping::TypeEnv, diags: &mut Vec<crate::diagnostics::Diagnostic>, filename: &str,
)
{
    let empty_tp = std::collections::BTreeSet::new();
    for s in stmts
    {
        let StmtKind::If { body, orelse, .. } = &s.kind else { continue; };
        if orelse.is_empty() { continue; }
        let (mut tv, mut ev) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        let (mut tc, mut ec) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        collect_branch_decls(body, &mut tv, &mut tc);
        collect_branch_decls(orelse, &mut ev, &mut ec);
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
        for (name, ts) in tc
        {
            let Some(es) = ec.get(name) else { continue; };
            if scopes.lookup_local(root, name).is_some() { continue; }
            let (StmtKind::ClassDef { type_params: ttp, bases: tb, fields: tf, methods: tm, body: tbody, decorators: td, is_private: tpriv, .. },
                 StmtKind::ClassDef { type_params: etp, bases: eb, fields: ef, methods: em, body: ebody, decorators: ed, is_private: epriv, .. }) = (&ts.kind, &es.kind) else { continue; };
            let c1 = crate::types::typesys::TType::Class(crate::analysis::_decl_bind::resolve_class_full(name, ttp, tb, tf, tm, tbody, td, env, diags, filename));
            let c2 = crate::types::typesys::TType::Class(crate::analysis::_decl_bind::resolve_class_full(name, etp, eb, ef, em, ebody, ed, env, diags, filename));
            let u = make_union(vec![c1, c2]);
            env.insert(name.to_string(), u.clone());
            scopes.define(root, Symbol::new(name, crate::types::typesys::TType::Type(Box::new(u)), SymbolKind::Class, ts.span.line, ts.span.col, *tpriv || *epriv));
        }
    }
}

fn collect_branch_decls<'a>(stmts: &'a [Stmt], vars: &mut std::collections::HashMap<&'a str, &'a Stmt>, clss: &mut std::collections::HashMap<&'a str, &'a Stmt>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { name, .. } => { vars.entry(name.as_str()).or_insert(s); }
            StmtKind::ClassDef { name, .. } => { clss.entry(name.as_str()).or_insert(s); }
            StmtKind::If { body, orelse, .. } =>
            {
                let (mut tv, mut ev) = (std::collections::HashMap::new(), std::collections::HashMap::new());
                let (mut tc, mut ec) = (std::collections::HashMap::new(), std::collections::HashMap::new());
                collect_branch_decls(body, &mut tv, &mut tc);
                collect_branch_decls(orelse, &mut ev, &mut ec);
                for (k, st) in tv { if ev.contains_key(k) { vars.entry(k).or_insert(st); } }
                for (k, st) in tc { if ec.contains_key(k) { clss.entry(k).or_insert(st); } }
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
