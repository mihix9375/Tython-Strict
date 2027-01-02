//! Iterative `Drop` implementation for `Expr` to guarantee O(1) stack usage.

use crate::syntax::ast::{Comprehension, Expr, ExprKind, FStringPart, SubscriptSlice};

fn is_expr_leaf(kind: &ExprKind) -> bool
{
    matches!(
        kind,
        ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Complex(_) | ExprKind::Str(_)
            | ExprKind::RawPyStr(_) | ExprKind::Bytes(_) | ExprKind::NoneLit | ExprKind::Ellipsis
            | ExprKind::Name(_)
    )
}

fn push_comps(generators: Vec<Comprehension>, exprs: &mut Vec<Expr>)
{
    for comp in generators
    {
        exprs.push(comp.target);
        exprs.push(comp.iter);
        exprs.extend(comp.ifs);
    }
}

fn push_expr_children(kind: ExprKind, exprs: &mut Vec<Expr>)
{
    match kind
    {
        ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Complex(_) | ExprKind::Str(_)
        | ExprKind::RawPyStr(_) | ExprKind::Bytes(_) | ExprKind::NoneLit | ExprKind::Ellipsis
        | ExprKind::Name(_) => {}
        ExprKind::FString { parts } =>
        {
            for part in parts { if let FStringPart::Interp { expr, fmt_exprs, .. } = part { exprs.push(*expr); exprs.extend(fmt_exprs); } }
        }
        ExprKind::Unary { operand, .. } => exprs.push(*operand),
        ExprKind::Lambda { params, body } =>
        {
            for p in params { if let Some(d) = p.default { exprs.push(d); } }
            exprs.push(*body);
        }
        ExprKind::Await(inner) | ExprKind::Yield(Some(inner)) | ExprKind::YieldFrom(inner) | ExprKind::Starred(inner) => exprs.push(*inner),
        ExprKind::Yield(None) => {}
        ExprKind::Attribute { value, .. } | ExprKind::NamedExpr { value, .. } => exprs.push(*value),
        ExprKind::Binary { left, right, .. } => { exprs.push(*left); exprs.push(*right); }
        ExprKind::BoolOp { values, .. }
        | ExprKind::List(values)
        | ExprKind::Set(values)
        | ExprKind::Tuple(values) => exprs.extend(values),
        ExprKind::Compare { left, comparators, .. } => { exprs.push(*left); exprs.extend(comparators); }
        ExprKind::IfExp { test, body, orelse } => { exprs.push(*test); exprs.push(*body); exprs.push(*orelse); }
        ExprKind::Subscript { value, slice } =>
        {
            exprs.push(*value);
            match *slice
            {
                SubscriptSlice::Index(idx) => exprs.push(*idx),
                SubscriptSlice::Slice { lower, upper, step } =>
                {
                    if let Some(e) = lower { exprs.push(*e); }
                    if let Some(e) = upper { exprs.push(*e); }
                    if let Some(e) = step { exprs.push(*e); }
                }
            }
        }
        ExprKind::Slice { lower, upper, step } =>
        {
            if let Some(e) = lower { exprs.push(*e); }
            if let Some(e) = upper { exprs.push(*e); }
            if let Some(e) = step { exprs.push(*e); }
        }
        ExprKind::Call { func, args, keywords } =>
        {
            exprs.push(*func);
            exprs.extend(args);
            for (_, v) in keywords { exprs.push(v); }
        }
        ExprKind::Dict(entries) =>
        {
            for (k, v) in entries { if let Some(ke) = k { exprs.push(ke); } exprs.push(v); }
        }
        ExprKind::ListComp { elt, generators }
        | ExprKind::SetComp { elt, generators }
        | ExprKind::GeneratorExp { elt, generators } => { exprs.push(*elt); push_comps(generators, exprs); }
        ExprKind::DictComp { key, value, generators } =>
        {
            exprs.push(*key);
            exprs.push(*value);
            push_comps(generators, exprs);
        }
    }
}

/// Iteratively drain a worklist of `Expr` nodes without recursive `Drop` frames.
pub(super) fn drain_exprs(mut exprs: Vec<Expr>)
{
    while let Some(mut cur) = exprs.pop()
    {
        if is_expr_leaf(&cur.kind) { continue; }
        let kind = std::mem::replace(&mut cur.kind, ExprKind::NoneLit);
        push_expr_children(kind, &mut exprs);
    }
}

impl Drop for Expr
{
    fn drop(&mut self)
    {
        if is_expr_leaf(&self.kind) { return; }
        let kind = std::mem::replace(&mut self.kind, ExprKind::NoneLit);
        let mut exprs = Vec::new();
        push_expr_children(kind, &mut exprs);
        drain_exprs(exprs);
    }
}
