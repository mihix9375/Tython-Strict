//! Expression type inference and checking for Tython.

use crate::analysis::_comp_check::{check_comp, check_dict_comp};
use crate::analysis::_ops_check::{check_bin_op, check_compare, check_unary_op};
use crate::analysis::builtins::{
    is_possibly_none, lookup_builtin_value, resolve_attribute, resolve_type_expr, FORBIDDEN_CALLS,
};
use crate::analysis::call_check::check_call_expr;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::lit_check::{check_dict_lit, check_seq, SeqKind};
use crate::analysis::narrowing::{combine_facts, extract_narrowing};
use crate::analysis::subscript_check::check_subscript;
use crate::syntax::ast::{BoolOpKind, Expr, ExprKind, FStringPart, UnaryOp};
use crate::types::format::format_type;
use crate::types::subtyping::{narrow_none, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, LiteralVal, TType};

/// Infer and validate the static type of an `Expr`, recording it in `ctx.expr_types`.
pub fn check_expr(expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let res = infer_expr(expr, ctx, expected);
    ctx.expr_types.insert(expr.id, res.clone());
    res
}

fn expects_literal(expected: Option<&TType>, env: &TypeEnv) -> bool
{
    let Some(exp) = expected else { return false; };
    match resolve_type(exp, env)
    {
        TType::Literal(_) => true,
        TType::Union(ms) => ms.iter().any(|m| matches!(resolve_type(m, env), TType::Literal(_))),
        _ => false,
    }
}

fn infer_expr(expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let lit = expects_literal(expected, &ctx.type_env);
    match &expr.kind
    {
        ExprKind::NoneLit => TType::none(),
        ExprKind::Bool(b) => if lit { TType::Literal(LiteralVal::Bool(*b)) } else { TType::bool() },
        ExprKind::Int(n) => if lit { TType::Literal(LiteralVal::Int(*n)) } else { TType::int() },
        ExprKind::Float(_) => TType::float(),
        ExprKind::Str(s) => if lit { TType::Literal(LiteralVal::Str(s.clone())) } else { TType::str() },
        ExprKind::Bytes(_) => TType::bytes(),
        ExprKind::Name(id) => check_name(id, expr, ctx),
        ExprKind::FString { parts } =>
        {
            for part in parts
            {
                if let FStringPart::Interp { expr: sub, .. } = part { check_expr(sub, ctx, None); }
            }
            TType::str()
        }
        ExprKind::Unary { op, operand } =>
        {
            if *op == UnaryOp::Neg && lit
            {
                if let ExprKind::Int(n) = operand.kind
                {
                    ctx.expr_types.insert(operand.id, TType::Literal(LiteralVal::Int(n)));
                    return TType::Literal(LiteralVal::Int(-n));
                }
            }
            check_unary_op(*op, operand, expr, ctx)
        }
        ExprKind::Binary { op, left, right } =>
        {
            let lt = check_expr(left, ctx, None);
            let rt = check_expr(right, ctx, None);
            check_bin_op(*op, &lt, &rt, expr, ctx)
        }
        ExprKind::BoolOp { op, values } => check_boolop(*op, values, ctx),
        ExprKind::Compare { left, ops, comparators } => check_compare(left, ops, comparators, expr, ctx),
        ExprKind::List(elts) => check_seq(SeqKind::List, elts, expr, ctx, expected),
        ExprKind::Set(elts) => check_seq(SeqKind::Set, elts, expr, ctx, expected),
        ExprKind::Tuple(elts) => check_seq(SeqKind::Tuple, elts, expr, ctx, expected),
        ExprKind::Dict(entries) => check_dict_lit(entries, expr, ctx, expected),
        ExprKind::ListComp { elt, generators } | ExprKind::GeneratorExp { elt, generators } =>
        {
            check_comp(elt, generators, false, ctx)
        }
        ExprKind::SetComp { elt, generators } => check_comp(elt, generators, true, ctx),
        ExprKind::DictComp { key, value, generators } => check_dict_comp(key, value, generators, ctx),
        ExprKind::Subscript { value, slice } => check_subscript(expr, value, slice, ctx),
        ExprKind::Attribute { value, attr } => check_attr(value, attr, expr, ctx),
        ExprKind::Call { func, args, keywords } => check_call_expr(expr, func, args, keywords, ctx, expected),
        ExprKind::IfExp { test, body, orelse } => check_ifexp(test, body, orelse, ctx, expected),
        ExprKind::Ellipsis | ExprKind::Lambda { .. } | ExprKind::Await(_) | ExprKind::Starred(_) =>
        {
            ctx.expr_error(expr, "TY204", "Unsupported expression");
            TType::Unknown
        }
    }
}

fn check_name(id: &str, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if FORBIDDEN_CALLS.contains(&id)
    {
        ctx.expr_error(expr, "TY301", format!("Forbidden dynamic reference '{id}'"));
        return TType::Never;
    }
    if let Some(found) = ctx.lookup_var(id) { return found; }
    if let Some(builtin) = lookup_builtin_value(id) { return builtin; }
    ctx.expr_error(expr, "TY202", format!("Undeclared identifier '{id}'"));
    TType::Never
}

fn check_boolop(op: BoolOpKind, values: &[Expr], ctx: &mut CheckContext) -> TType
{
    let prev_facts = ctx.facts.clone();
    let is_and = op == BoolOpKind::And;
    let mut val_types = Vec::with_capacity(values.len());
    for (idx, val) in values.iter().enumerate()
    {
        let vt = check_expr(val, ctx, None);
        val_types.push(vt);
        if idx + 1 < values.len()
        {
            let (t_f, e_f) = extract_narrowing(
                val,
                &|n| ctx.lookup_var(n),
                &|e| resolve_type_expr(e, ctx),
                &ctx.type_env,
            );
            ctx.facts = combine_facts(&ctx.facts, if is_and { &t_f } else { &e_f });
        }
    }
    ctx.facts = prev_facts;
    if !is_and && val_types.len() > 1
    {
        let last = val_types.pop().unwrap();
        let mut narrowed: Vec<TType> = val_types.iter().map(|v| narrow_none(&resolve_type(v, &ctx.type_env), false)).collect();
        narrowed.push(last);
        return make_union(narrowed);
    }
    make_union(val_types)
}

fn check_attr(value: &Expr, attr: &str, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let raw = check_expr(value, ctx, None);
    let obj_t = resolve_type(&raw, &ctx.type_env);
    if matches!(obj_t, TType::Never) { return TType::Never; }
    if matches!(obj_t, TType::Unknown)
    {
        ctx.expr_error(value, "TY205", "Cannot access attribute on 'unknown' without narrowing");
        return TType::Never;
    }
    if is_possibly_none(&obj_t)
    {
        ctx.expr_error(value, "TY206", format!("Cannot access attribute on possibly None '{}'", format_type(&obj_t)));
        return TType::Never;
    }
    resolve_attribute(&obj_t, attr, expr, ctx)
}

fn check_ifexp(
    test: &Expr,
    body: &Expr,
    orelse: &Expr,
    ctx: &mut CheckContext,
    expected: Option<&TType>,
) -> TType
{
    check_expr(test, ctx, None);
    let (t_f, e_f) = extract_narrowing(
        test,
        &|n| ctx.lookup_var(n),
        &|e| resolve_type_expr(e, ctx),
        &ctx.type_env,
    );
    let prev = ctx.facts.clone();
    ctx.facts = combine_facts(&prev, &t_f);
    let t_a = check_expr(body, ctx, expected);
    ctx.facts = combine_facts(&prev, &e_f);
    let t_b = check_expr(orelse, ctx, expected);
    ctx.facts = prev;
    make_union(vec![t_a, t_b])
}
