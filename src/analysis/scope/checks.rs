//! Scope rebinding checks, `global`/`nonlocal` checks, and local-decl pre-scan.

use std::collections::{BTreeSet, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::flow::state::walk_expr_mutations;
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind, Pattern, PatternKind, Stmt, StmtKind, SubscriptSlice};
use crate::syntax::token::Span;

/// Reject rebinding any symbol that is not a mutable `Let` or `Param` (`TY203`).
pub(crate) fn check_not_const_rebind(name: &str, span: Span, ctx: &mut CheckContext) -> bool
{
    if let Some(sym) = ctx.scopes.lookup(ctx.scope, name)
    {
        if !matches!(sym.kind, SymbolKind::Let | SymbolKind::Param)
        {
            let msg = format!("Cannot reassign/rebind constant or declaration '{name}'");
            if sym.kind == SymbolKind::Const { ctx.span_error_hint(span, "TY203", msg, format!("help: declare '{name}' with `let` instead of `const` to make it mutable")); }
            else { ctx.span_error(span, "TY203", msg); }
            return false;
        }
    }
    true
}

/// Report an undeclared variable once per function or module scope with a `let` declaration hint.
pub(crate) fn report_undeclared_var(id: &str, op: Option<&str>, span: Span, ctx: &mut CheckContext)
{
    if ctx.scopes.is_undeclared_reported(ctx.scope, id) { return; }
    ctx.scopes.mark_undeclared(if ctx.in_func { ctx.fn_scope } else { ctx.scope }, id);
    let hint = if op.is_none() { format!("help: declare new variables with 'let' or 'const' (e.g. `let {id} = ...`)") }
    else { format!("help: declare '{id}' with `let {id} = ...` before updating it") };
    ctx.span_error_hint(span, "TY202", format!("Undeclared variable '{id}'"), hint);
}

/// Check `global x, ...`: target must exist in module root scope as `Let`.
pub(crate) fn check_global(names: &[String], span: Span, ctx: &mut CheckContext)
{
    let root = ctx.scopes.root();
    for name in names
    {
        match ctx.scopes.lookup_local(root, name)
        {
            None => ctx.span_error(span, "TY202", format!("Global variable '{name}' is not declared at module level")),
            Some(sym) if !matches!(sym.kind, SymbolKind::Let) =>
                ctx.span_error(span, "TY203", format!("Cannot declare global '{name}' on non-let binding")),
            _ => {}
        }
    }
}

/// Check `nonlocal x, ...`: must be inside a function with an enclosing `Let`/`Param` below module root.
pub(crate) fn check_nonlocal(names: &[String], span: Span, ctx: &mut CheckContext)
{
    if !ctx.in_func { ctx.span_error(span, "TY204", "'nonlocal' outside function"); return; }
    let root = ctx.scopes.root();
    let Some(parent) = ctx.scopes.parent(ctx.fn_scope) else
    {
        ctx.span_error(span, "TY202", "No enclosing scope for 'nonlocal'");
        return;
    };
    for name in names
    {
        match ctx.scopes.lookup_below(parent, root, name)
        {
            None => ctx.span_error(span, "TY202", format!("No binding for nonlocal '{name}' found")),
            Some(sym) if !matches!(sym.kind, SymbolKind::Let | SymbolKind::Param) =>
                ctx.span_error(span, "TY203", format!("Cannot bind nonlocal '{name}' to non-mutable binding")),
            _ => {}
        }
    }
}

/// Collect variable names bound by an assignment, `for`, or `with` target expression.
pub(crate) fn collect_target_names(expr: &Expr, out: &mut HashSet<String>)
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Name(id) => { out.insert(id.clone()); }
            ExprKind::Tuple(elts) | ExprKind::List(elts) => stack.extend(elts.iter()),
            ExprKind::Starred(inner) => stack.push(inner),
            _ => {}
        }
    }
}

/// Collect variable names bound by a `match` pattern.
pub(crate) fn collect_pattern_names(pat: &Pattern, out: &mut HashSet<String>)
{
    let mut stack = vec![pat];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            PatternKind::MatchAs { pattern, name } =>
            {
                if let Some(n) = name { out.insert(n.clone()); }
                if let Some(sub) = pattern { stack.push(sub); }
            }
            PatternKind::MatchOr(ps) | PatternKind::MatchSequence(ps) => stack.extend(ps.iter()),
            PatternKind::MatchMapping { patterns, rest, .. } => { if let Some(r) = rest { out.insert(r.clone()); } stack.extend(patterns.iter()); }
            PatternKind::MatchClass { patterns, kwd_patterns, .. } => { stack.extend(patterns.iter()); stack.extend(kwd_patterns.iter()); }
            PatternKind::MatchStar(Some(n)) => { out.insert(n.clone()); }
            _ => {}
        }
    }
}

fn scan_del(expr: &Expr, vars: &mut HashSet<String>, dicts: &mut HashSet<String>)
{
    let mut stack = vec![expr];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Name(id) => { vars.insert(id.clone()); }
            ExprKind::Tuple(elts) | ExprKind::List(elts) => stack.extend(elts.iter()),
            ExprKind::Subscript { value, slice } =>
            {
                if let ExprKind::Name(d) = &value.kind { dicts.insert(d.clone()); }
                walk_expr_mutations(value, vars, dicts, false);
                if let SubscriptSlice::Index(i) = slice.as_ref() { walk_expr_mutations(i, vars, dicts, false); }
            }
            _ => walk_expr_mutations(cur, vars, dicts, false),
        }
    }
}

/// Shared iterative statement walker for both local-decl pre-scan and mutation analysis.
pub(crate) fn scan_stmts_names(stmts: &[Stmt], for_decls: bool) -> (HashSet<String>, HashSet<String>)
{
    let (mut vars, mut dicts) = (HashSet::new(), HashSet::new());
    let mut excluded = BTreeSet::new();
    let mut stack: Vec<&Stmt> = stmts.iter().collect();
    while let Some(s) = stack.pop()
    {
        match &s.kind
        {
            StmtKind::Global(ns) | StmtKind::Nonlocal(ns) if for_decls => excluded.extend(ns.iter().cloned()),
            StmtKind::FuncDef { name, .. } | StmtKind::ClassDef { name, .. } => { vars.insert(name.clone()); }
            StmtKind::InterfaceDef { name, .. } | StmtKind::TypeAlias { name, .. } if for_decls => { vars.insert(name.clone()); }
            StmtKind::VarDecl { name, value, .. } => { vars.insert(name.clone()); if let Some(v) = value { walk_expr_mutations(v, &mut vars, &mut dicts, for_decls); } }
            StmtKind::Import { names } | StmtKind::ImportFrom { names, .. } if for_decls =>
                for (n, al) in names { if n != "*" { vars.insert(al.clone().unwrap_or_else(|| n.split('.').next().unwrap_or(n).to_string())); } },
            StmtKind::Assign { target, value, .. } =>
            {
                if !for_decls { collect_target_names(target, &mut vars); walk_expr_mutations(target, &mut vars, &mut dicts, false); }
                walk_expr_mutations(value, &mut vars, &mut dicts, for_decls);
            }
            StmtKind::AssignChain { targets, value } =>
            {
                if !for_decls { for t in targets { collect_target_names(t, &mut vars); walk_expr_mutations(t, &mut vars, &mut dicts, false); } }
                walk_expr_mutations(value, &mut vars, &mut dicts, for_decls);
            }
            StmtKind::Del { targets } if !for_decls => for t in targets { scan_del(t, &mut vars, &mut dicts); },
            StmtKind::For { target, iter_expr, body, orelse, .. } =>
                { collect_target_names(target, &mut vars); walk_expr_mutations(iter_expr, &mut vars, &mut dicts, for_decls); stack.extend(body.iter()); stack.extend(orelse.iter()); }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                stack.extend(body.iter()); stack.extend(orelse.iter()); stack.extend(finalbody.iter());
                for h in handlers { if let Some(hn) = &h.name { vars.insert(hn.clone()); } if let Some(e) = &h.exc_type { walk_expr_mutations(e, &mut vars, &mut dicts, for_decls); } stack.extend(h.body.iter()); }
            }
            StmtKind::Match { subject, cases } =>
                { walk_expr_mutations(subject, &mut vars, &mut dicts, for_decls); for c in cases { collect_pattern_names(&c.pattern, &mut vars); if let Some(g) = &c.guard { walk_expr_mutations(g, &mut vars, &mut dicts, for_decls); } stack.extend(c.body.iter()); } }
            StmtKind::With { items, body, .. } =>
                { for it in items { walk_expr_mutations(&it.context, &mut vars, &mut dicts, for_decls); if let Some(t) = &it.target { collect_target_names(t, &mut vars); } } stack.extend(body.iter()); }
            StmtKind::If { test, body, orelse } => { walk_expr_mutations(test, &mut vars, &mut dicts, for_decls); stack.extend(body.iter()); stack.extend(orelse.iter()); }
            StmtKind::While { test, body, orelse } => { walk_expr_mutations(test, &mut vars, &mut dicts, for_decls); stack.extend(body.iter()); stack.extend(orelse.iter()); }
            StmtKind::Return { value: Some(e) } | StmtKind::ExprStmt(e) => walk_expr_mutations(e, &mut vars, &mut dicts, for_decls),
            StmtKind::Raise { exc, cause } => for e in [exc, cause].into_iter().flatten() { walk_expr_mutations(e, &mut vars, &mut dicts, for_decls); },
            StmtKind::Assert { test, msg } => { walk_expr_mutations(test, &mut vars, &mut dicts, for_decls); if let Some(m) = msg { walk_expr_mutations(m, &mut vars, &mut dicts, for_decls); } }
            _ => {}
        }
    }
    if for_decls { for name in &excluded { vars.remove(name); } }
    (vars, dicts)
}

/// Verify all alternatives in an OR-pattern bind the same set of names (`#249`).
pub(crate) fn check_or_pattern_names(patterns: &[Pattern], ctx: &mut CheckContext)
{
    let Some((first_p, rest_ps)) = patterns.split_first() else { return; };
    let mut first_names = HashSet::new();
    collect_pattern_names(first_p, &mut first_names);
    for p in rest_ps
    {
        let mut names = HashSet::new();
        collect_pattern_names(p, &mut names);
        if names != first_names { ctx.span_error(p.span, "TY001", "Alternative patterns bind different names"); return; }
    }
}

/// Pre-scan function body statements for locally declared names, stopping before nested
/// `FuncDef`/`ClassDef` and excluding `global`/`nonlocal` names.
pub(crate) fn collect_fn_local_decls(stmts: &[Stmt]) -> HashSet<String> { scan_stmts_names(stmts, true).0 }
