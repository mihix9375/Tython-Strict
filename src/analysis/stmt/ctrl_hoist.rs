//! Branch declaration hoisting (`#159`) and `for`/`with` target binding.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::decls::dataclass::DcAliases;
use crate::analysis::decls::decl_bind::resolve_class_full;
use crate::analysis::flow::narrow_assigned_type;
use crate::analysis::narrowing::NarrowFacts;
use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::scope::{ScopeId, ScopeTable, Symbol, SymbolKind};
use crate::analysis::stmt::assign::assign_target_val;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, VarKind};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, TType};

/// Hoist variables/classes/imports defined in all surviving branches into `ctx.scope` (`#159`, `#198`).
pub(super) fn hoist_if_decls(then_scope: ScopeId, else_scope: Option<ScopeId>, then_t: bool, else_t: bool, ctx: &mut CheckContext)
{
    if !then_t && !else_t && else_scope.is_none() { return; }
    let mut surviving = Vec::new();
    if !then_t { surviving.push((then_scope, None)); }
    if !else_t { if let Some(es) = else_scope { surviving.push((es, None)); } }
    hoist_common_decls(&surviving, ctx);
}

/// Hoist symbols defined in all surviving `try`/`except` scopes, excluding `except as` names (`#198`, `#228`).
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
                TType::Type(inner) => (**inner).clone(),
                TType::Union(ms) if ms.iter().all(|m| matches!(m, TType::Type(_))) =>
                    make_union(ms.iter().filter_map(|m| if let TType::Type(i) = m { Some((**i).clone()) } else { None }).collect()),
                other => other.clone(),
            };
            ctx.type_env.insert(sym.name.clone(), unwrapped);
        }
        else if matches!(sym.kind, SymbolKind::Import | SymbolKind::TypeAlias) && matches!(sym.ty, TType::Module(_))
        {
            ctx.type_env.insert(sym.name.clone(), sym.ty.clone());
        }
        ctx.scopes.redefine(ctx.scope, sym);
    }
}

/// Pre-bind top-level `VarDecl`s and `ClassDef`s declared in both branches of an `if`/`else` (`#159`, `#238`).
pub(crate) fn prebind_if_vars(
    stmts: &[Stmt], scopes: &mut ScopeTable, root: ScopeId,
    env: &mut TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str, dc_aliases: Option<&DcAliases>,
)
{
    let empty_tp = BTreeSet::new();
    for s in stmts
    {
        let StmtKind::If { body, orelse, .. } = &s.kind else { continue; };
        if orelse.is_empty() { continue; }
        let (mut tv, mut ev, mut tc, mut ec) = (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new());
        collect_branch_decls(body, &mut tv, &mut tc);
        collect_branch_decls(orelse, &mut ev, &mut ec);
        for (name, tss) in tv
        {
            let Some(ess) = ev.get(name) else { continue; };
            if scopes.lookup_local(root, name).is_some() { continue; }
            let (mut tys, mut all_const, mut any_priv) = (Vec::new(), true, false);
            let mut first_span = None;
            for vs in tss.into_iter().chain(ess.iter().copied())
            {
                let StmtKind::VarDecl { kind, type_ann, is_private, .. } = &vs.kind else { continue; };
                if first_span.is_none() { first_span = Some(vs.span); }
                tys.push(type_ann.as_ref().map(|a| resolve_type_node(a, env, diags, filename, &empty_tp, None)).unwrap_or(TType::Unknown));
                all_const &= *kind == VarKind::Const;
                any_priv |= *is_private;
            }
            if let Some(sp) = first_span
            {
                let sk = if all_const { SymbolKind::Const } else { SymbolKind::Let };
                scopes.define(root, Symbol::new(name, make_union(tys), sk, sp.line, sp.col, any_priv));
            }
        }
        for (name, tss) in tc
        {
            let Some(ess) = ec.get(name) else { continue; };
            if scopes.lookup_local(root, name).is_some() { continue; }
            let (mut tys, mut any_priv, mut first_span) = (Vec::new(), false, None);
            for cs in tss.into_iter().chain(ess.iter().copied())
            {
                let StmtKind::ClassDef { type_params, type_param_specs, bases, fields, methods, body, decorators, is_private, .. } = &cs.kind else { continue; };
                if first_span.is_none() { first_span = Some(cs.span); }
                let mut cls = resolve_class_full(name, type_params, type_param_specs, bases, fields, methods, body, decorators, env, diags, filename, cs.span, dc_aliases);
                crate::analysis::decls::legacy_bind::finalize_special_class(cs, bases, &mut cls, env, diags, filename);
                let ct = TType::Class(cls.clone());
                env.insert(cls.def_id, ct.clone());
                tys.push(ct);
                any_priv |= *is_private;
            }
            if let Some(sp) = first_span
            {
                let u = make_union(tys);
                env.insert(name.to_string(), u.clone());
                scopes.define(root, Symbol::new(name, TType::Type(Box::new(u)), SymbolKind::Class, sp.line, sp.col, any_priv));
            }
        }
    }
}

fn collect_branch_decls<'a>(stmts: &'a [Stmt], vars: &mut HashMap<&'a str, Vec<&'a Stmt>>, clss: &mut HashMap<&'a str, Vec<&'a Stmt>>)
{
    for s in stmts
    {
        match &s.kind
        {
            StmtKind::VarDecl { name, .. } => { vars.entry(name.as_str()).or_insert_with(|| vec![s]); }
            StmtKind::ClassDef { name, .. } => { clss.entry(name.as_str()).or_insert_with(|| vec![s]); }
            StmtKind::If { body, orelse, .. } if !orelse.is_empty() =>
            {
                let (mut tv, mut ev, mut tc, mut ec) = (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new());
                collect_branch_decls(body, &mut tv, &mut tc);
                collect_branch_decls(orelse, &mut ev, &mut ec);
                for (k, mut st) in tv { if let Some(mut es) = ev.remove(k) { st.append(&mut es); vars.entry(k).or_insert(st); } }
                for (k, mut st) in tc { if let Some(mut es) = ec.remove(k) { st.append(&mut es); clss.entry(k).or_insert(st); } }
            }
            _ => {}
        }
    }
}

/// Bind `for` or `with` target variables (honoring fn-scope shadowing `#98`, drop stale facts `#73`, check sub/attr `#80`).
#[allow(clippy::too_many_arguments)]
pub(super) fn bind_target(
    target: &Expr, elem_t: &TType, val_expr: &Expr, line: usize, col: usize,
    dst_scope: ScopeId, facts: &mut NarrowFacts, ctx: &mut CheckContext,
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
                Some(sym) => if check_not_const_rebind(id, target.span, ctx)
                {
                    if !is_assignable(elem_t, &sym.ty, &ctx.type_env) { ctx.error(line, col, "TY204", format!("Target '{id}' type mismatch")); }
                    facts.invalidate_var(id);
                    if let Some(nt) = narrow_assigned_type(&sym.ty, elem_t, &ctx.type_env) { facts.set_var_type(id.clone(), nt); }
                    ctx.flow.unassigned.remove(id); ctx.flow.fn_aliases.remove(id); ctx.record_loop_write(id);
                },
            }
        }
        ExprKind::Subscript { .. } | ExprKind::Attribute { .. } => assign_target_val(target, elem_t, val_expr, target.span, ctx),
        ExprKind::Starred(inner) => bind_target(inner, &TType::List(Box::new(elem_t.clone())), val_expr, line, col, dst_scope, facts, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let res = resolve_type(elem_t, &ctx.type_env);
            if let TType::Tuple { elems, variadic: false } = &res
            {
                if elems.len() == elts.len() { for (sub, st) in elts.iter().zip(elems.iter()) { bind_target(sub, st, val_expr, line, col, dst_scope, facts, ctx); } return; }
            }
            let u = match &res { TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e) | TType::Iterator(e) => (**e).clone(), TType::Tuple { elems, .. } if !elems.is_empty() => make_union(elems.clone()), _ => TType::Unknown };
            for sub in elts { bind_target(sub, &u, val_expr, line, col, dst_scope, facts, ctx); }
        }
        _ => {}
    }
}
