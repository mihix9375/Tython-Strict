//! Exhaustive (wildcard-free) AST walkers and target/literal extraction helpers.
//! Adding a new AST variant causes a compile error here so analyses cannot silently miss it.

use std::collections::HashSet;

use crate::syntax::ast::{Expr, ExprKind, FStringPart, Pattern, PatternKind, Stmt, StmtKind, SubscriptSlice, UnaryOp};
use crate::types::typesys::LiteralVal;

/// Visit every direct child expression of `expr` (exhaustively matching all `ExprKind` variants).
pub(crate) fn for_each_expr_child<'a>(expr: &'a Expr, include_lambdas: bool, f: &mut impl FnMut(&'a Expr))
{
    match &expr.kind
    {
        ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Complex(_) | ExprKind::Str(_)
        | ExprKind::RawPyStr(_) | ExprKind::Bytes(_) | ExprKind::NoneLit | ExprKind::Ellipsis
        | ExprKind::Name(_) => {}
        ExprKind::FString { parts } => for p in parts { if let FStringPart::Interp { expr: sub, fmt_exprs, .. } = p { f(sub); for fe in fmt_exprs { f(fe); } } },
        ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Yield(Some(operand))
        | ExprKind::YieldFrom(operand) | ExprKind::Starred(operand)
        | ExprKind::Attribute { value: operand, .. } | ExprKind::NamedExpr { value: operand, .. } => f(operand),
        ExprKind::Yield(None) => {}
        ExprKind::Binary { left, right, .. } => { f(left); f(right); }
        ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Set(values) | ExprKind::Tuple(values) =>
            for v in values { f(v); },
        ExprKind::Compare { left, comparators, .. } => { f(left); for c in comparators { f(c); } }
        ExprKind::IfExp { test, body, orelse } => { f(test); f(body); f(orelse); }
        ExprKind::Subscript { value, slice } =>
        {
            f(value);
            match slice.as_ref()
            {
                SubscriptSlice::Index(i) => f(i),
                SubscriptSlice::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { f(p); },
            }
        }
        ExprKind::Slice { lower, upper, step } => for p in [lower, upper, step].into_iter().flatten() { f(p); },
        ExprKind::Call { func, args, keywords } => { f(func); for a in args { f(a); } for (_, kv) in keywords { f(kv); } }
        ExprKind::Dict(entries) => for (k, v) in entries { if let Some(ke) = k { f(ke); } f(v); },
        ExprKind::ListComp { elt, generators } | ExprKind::SetComp { elt, generators }
        | ExprKind::GeneratorExp { elt, generators } =>
            { f(elt); for g in generators { f(&g.iter); for c in &g.ifs { f(c); } } }
        ExprKind::DictComp { key, value, generators } =>
            { f(key); f(value); for g in generators { f(&g.iter); for c in &g.ifs { f(c); } } }
        ExprKind::Lambda { params, body } =>
            if include_lambdas { for p in params { if let Some(d) = &p.default { f(d); } } f(body); },
    }
}

/// Visit every top-level expression directly attached to `stmt` (not descending into child blocks).
pub(crate) fn for_each_stmt_expr<'a>(stmt: &'a Stmt, f: &mut impl FnMut(&'a Expr))
{
    match &stmt.kind
    {
        StmtKind::Import { .. } | StmtKind::ImportFrom { .. } | StmtKind::TypeAlias { .. }
        | StmtKind::InterfaceDef { .. } | StmtKind::Global(_) | StmtKind::Nonlocal(_)
        | StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
        StmtKind::FuncDef { params, decorators, .. } =>
            { for p in params { if let Some(d) = &p.default { f(d); } } for d in decorators { f(d); } }
        StmtKind::ClassDef { bases, keywords, decorators, .. } =>
            { for b in bases { f(b); } for (_, kv) in keywords { f(kv); } for d in decorators { f(d); } }
        StmtKind::VarDecl { value, .. } | StmtKind::Return { value } => if let Some(v) = value { f(v); },
        StmtKind::VarUnpack { target, value, .. } => { f(target); f(value); }
        StmtKind::AnnAssign { target, value, .. } => { f(target); if let Some(v) = value { f(v); } }
        StmtKind::Assign { target, value, .. } => { f(target); f(value); }
        StmtKind::AssignChain { targets, value } => { for t in targets { f(t); } f(value); }
        StmtKind::Raise { exc, cause } => { if let Some(e) = exc { f(e); } if let Some(c) = cause { f(c); } }
        StmtKind::Assert { test, msg } => { f(test); if let Some(m) = msg { f(m); } }
        StmtKind::Del { targets } => for t in targets { f(t); },
        StmtKind::With { items, .. } => for it in items { f(&it.context); if let Some(t) = &it.target { f(t); } },
        StmtKind::If { test, .. } | StmtKind::While { test, .. } => f(test),
        StmtKind::For { target, iter_expr, .. } => { f(target); f(iter_expr); }
        StmtKind::Try { handlers, .. } => for h in handlers { if let Some(et) = &h.exc_type { f(et); } },
        StmtKind::Match { subject, cases } => { f(subject); for c in cases { if let Some(g) = &c.guard { f(g); } } }
        StmtKind::ExprStmt(e) => f(e),
    }
}

/// Visit every child statement block of `stmt` without double-visiting `ClassDef.methods`.
pub(crate) fn for_each_stmt_block<'a>(stmt: &'a Stmt, include_defs: bool, f: &mut impl FnMut(&'a [Stmt]))
{
    match &stmt.kind
    {
        StmtKind::Import { .. } | StmtKind::ImportFrom { .. } | StmtKind::TypeAlias { .. }
        | StmtKind::InterfaceDef { .. } | StmtKind::VarDecl { .. } | StmtKind::VarUnpack { .. }
        | StmtKind::AnnAssign { .. } | StmtKind::Assign { .. }
        | StmtKind::AssignChain { .. } | StmtKind::Return { .. } | StmtKind::Raise { .. }
        | StmtKind::Assert { .. } | StmtKind::Del { .. } | StmtKind::Global(_)
        | StmtKind::Nonlocal(_) | StmtKind::ExprStmt(_) | StmtKind::Pass
        | StmtKind::Break | StmtKind::Continue => {}
        StmtKind::If { body, orelse, .. } | StmtKind::While { body, orelse, .. } | StmtKind::For { body, orelse, .. } =>
            { f(body); f(orelse); }
        StmtKind::With { body, .. } => f(body),
        StmtKind::Try { body, handlers, orelse, finalbody } =>
            { f(body); for h in handlers { f(&h.body); } f(orelse); f(finalbody); }
        StmtKind::Match { cases, .. } => for c in cases { f(&c.body); },
        StmtKind::FuncDef { body, .. } => if include_defs { f(body); },
        StmtKind::ClassDef { methods, body, .. } => if include_defs { f(body); f(methods); },
    }
}

/// Collect all variable names bound by an assignment or `for` target expression.
pub(crate) fn collect_target_names(expr: &Expr, out: &mut HashSet<String>)
{
    match &expr.kind
    {
        ExprKind::Name(n) => { out.insert(n.clone()); }
        ExprKind::Tuple(es) | ExprKind::List(es) => for e in es { collect_target_names(e, out); },
        ExprKind::Starred(i) => collect_target_names(i, out),
        _ => {}
    }
}

/// Collect all variable names bound by a `match` pattern.
pub(crate) fn collect_pattern_names(pat: &Pattern, out: &mut HashSet<String>)
{
    match &pat.kind
    {
        PatternKind::MatchAs { pattern, name } =>
            { if let Some(p) = pattern { collect_pattern_names(p, out); } if let Some(n) = name { out.insert(n.clone()); } }
        PatternKind::MatchStar(Some(n)) => { out.insert(n.clone()); }
        PatternKind::MatchStar(None) | PatternKind::MatchSingleton(_) | PatternKind::MatchValue(_) => {}
        PatternKind::MatchOr(ps) | PatternKind::MatchSequence(ps) => for p in ps { collect_pattern_names(p, out); },
        PatternKind::MatchMapping { patterns, rest, .. } =>
            { for p in patterns { collect_pattern_names(p, out); } if let Some(r) = rest { out.insert(r.clone()); } }
        PatternKind::MatchClass { patterns, kwd_patterns, .. } =>
            { for p in patterns { collect_pattern_names(p, out); } for p in kwd_patterns { collect_pattern_names(p, out); } }
    }
}

/// Return `true` if `target` contains any subscript element (e.g. `del d[k]` or `del a, d[k]`).
pub(crate) fn target_has_subscript(t: &Expr) -> bool
{
    match &t.kind
    {
        ExprKind::Subscript { .. } => true,
        ExprKind::Tuple(es) | ExprKind::List(es) => es.iter().any(target_has_subscript),
        ExprKind::Starred(i) => target_has_subscript(i),
        _ => false,
    }
}

/// Extract a constant literal (`Some(None)` for `None`, `Some(Some(v))` for bool/int/str/bytes).
pub(crate) fn extract_const_literal(expr: &Expr) -> Option<Option<LiteralVal>>
{
    match &expr.kind
    {
        ExprKind::NoneLit => Some(None),
        ExprKind::Bool(b) => Some(Some(LiteralVal::Bool(*b))),
        ExprKind::Int(n) => n.parse::<i128>().ok().map(|v| Some(LiteralVal::Int(v))),
        ExprKind::Str(s) => Some(Some(LiteralVal::Str(s.clone()))),
        ExprKind::Bytes(b) => Some(Some(LiteralVal::Bytes(b.clone()))),
        ExprKind::Unary { op: UnaryOp::Neg, operand } => match &operand.kind
        {
            ExprKind::Int(n) => format!("-{n}").parse::<i128>().ok().map(|v| Some(LiteralVal::Int(v))),
            _ => None,
        },
        ExprKind::Unary { op: UnaryOp::Pos, operand } => match &operand.kind
        {
            ExprKind::Int(n) => n.parse::<i128>().ok().map(|v| Some(LiteralVal::Int(v))),
            _ => None,
        },
        _ => None,
    }
}
