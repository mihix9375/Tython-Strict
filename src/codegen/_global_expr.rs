//! Iterative expression, pattern, and target walkers for `_global_scan`.

use crate::codegen::_global_scan::ScopeScan;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Pattern, PatternKind, SubscriptSlice};

/// Walk a `match` pattern iteratively for capture bindings and embedded value expressions.
pub(super) fn scan_pattern(scan: &mut ScopeScan, pat: &Pattern)
{
    let mut stack = vec![pat];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            PatternKind::MatchAs { pattern, name } =>
            {
                if let Some(n) = name
                {
                    scan.assigned.insert(n.clone());
                    scan.hard_locals.insert(n.clone());
                }
                if let Some(p) = pattern { stack.push(p); }
            }
            PatternKind::MatchOr(ps) | PatternKind::MatchSequence(ps) => stack.extend(ps.iter()),
            PatternKind::MatchMapping { keys, patterns, rest } =>
            {
                for k in keys { scan_expr(scan, k); }
                if let Some(r) = rest
                {
                    scan.assigned.insert(r.clone());
                    scan.hard_locals.insert(r.clone());
                }
                stack.extend(patterns.iter());
            }
            PatternKind::MatchClass { cls, patterns, kwd_patterns, .. } =>
            {
                scan_expr(scan, cls);
                stack.extend(patterns.iter().chain(kwd_patterns.iter()));
            }
            PatternKind::MatchStar(Some(n)) =>
            {
                scan.assigned.insert(n.clone());
                scan.hard_locals.insert(n.clone());
            }
            PatternKind::MatchValue(e) => scan_expr(scan, e),
            PatternKind::MatchSingleton(_) | PatternKind::MatchStar(None) => {}
        }
    }
}

/// Walk an assignment/deletion/`for`/`with` target iteratively for assigned `Name`s.
pub(super) fn scan_target(scan: &mut ScopeScan, target: &Expr, bind: bool)
{
    let mut stack = vec![target];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::Name(n) =>
            {
                scan.assigned.insert(n.clone());
                if bind { scan.hard_locals.insert(n.clone()); }
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => stack.extend(xs.iter()),
            ExprKind::Starred(inner) => stack.push(inner),
            ExprKind::Attribute { value, .. } => scan_expr(scan, value),
            ExprKind::Subscript { value, slice } =>
            {
                scan_expr(scan, value);
                push_slice(slice, &mut |e| scan_expr(scan, e));
            }
            _ => scan_expr(scan, cur),
        }
    }
}

/// Walk an expression tree iteratively for `NamedExpr` (`:=`) bindings.
pub(super) fn scan_expr(scan: &mut ScopeScan, root: &Expr)
{
    let mut stack = vec![root];
    while let Some(cur) = stack.pop()
    {
        match &cur.kind
        {
            ExprKind::NamedExpr { target, value } =>
            {
                scan.assigned.insert(target.clone());
                scan.hard_locals.insert(target.clone());
                scan.soft_bindings.insert(target.clone());
                stack.push(value);
            }
            ExprKind::FString { parts } =>
            {
                for p in parts
                {
                    if let FStringPart::Interp { expr, .. } = p { stack.push(expr); }
                }
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Attribute { value: operand, .. }
            | ExprKind::Await(operand)
            | ExprKind::Yield(Some(operand))
            | ExprKind::YieldFrom(operand)
            | ExprKind::Starred(operand) => stack.push(operand),
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::BoolOp { values, .. }
            | ExprKind::List(values)
            | ExprKind::Set(values)
            | ExprKind::Tuple(values) => stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } =>
            {
                stack.push(left);
                stack.extend(comparators.iter());
            }
            ExprKind::IfExp { test, body, orelse } =>
            {
                stack.push(test);
                stack.push(body);
                stack.push(orelse);
            }
            ExprKind::Subscript { value, slice } =>
            {
                stack.push(value);
                push_slice(slice, &mut |e| stack.push(e));
            }
            ExprKind::Call { func, args, keywords } =>
            {
                stack.push(func);
                stack.extend(args.iter());
                for (_, v) in keywords { stack.push(v); }
            }
            ExprKind::Dict(entries) =>
            {
                for (k, v) in entries
                {
                    if let Some(ke) = k { stack.push(ke); }
                    stack.push(v);
                }
            }
            ExprKind::ListComp { elt, generators }
            | ExprKind::SetComp { elt, generators }
            | ExprKind::GeneratorExp { elt, generators } =>
            {
                stack.push(elt);
                for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); }
            }
            ExprKind::DictComp { key, value, generators } =>
            {
                stack.push(key);
                stack.push(value);
                for g in generators { stack.push(&g.iter); stack.extend(g.ifs.iter()); }
            }
            ExprKind::Lambda { params, .. } =>
            {
                for p in params { if let Some(d) = &p.default { stack.push(d); } }
            }
            ExprKind::Slice { lower, upper, step } => for e in [lower, upper, step].into_iter().flatten() { stack.push(e); },
            ExprKind::Bool(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Complex(_)
            | ExprKind::Str(_)
            | ExprKind::RawPyStr(_)
            | ExprKind::Bytes(_)
            | ExprKind::NoneLit
            | ExprKind::Ellipsis
            | ExprKind::Yield(None)
            | ExprKind::Name(_) => {}
        }
    }
}

fn push_slice<'a>(slice: &'a SubscriptSlice, push: &mut impl FnMut(&'a Expr))
{
    match slice
    {
        SubscriptSlice::Index(e) => push(e),
        SubscriptSlice::Slice { lower, upper, step } =>
        {
            for e in [lower, upper, step].into_iter().flatten() { push(e); }
        }
    }
}
