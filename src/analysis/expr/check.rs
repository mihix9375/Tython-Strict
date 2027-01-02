//! Expression type inference and iterative operator checking for Tython.

use crate::analysis::builtins::{lookup_builtin_value, resolve_attribute, FORBIDDEN_CALLS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::comp::{check_comp, check_dict_comp, check_lambda, check_named_expr, CompKind};
use crate::analysis::expr::dict_get::{check_await, check_call_and_post};
use crate::analysis::expr::expected::expects_literal;
use crate::analysis::expr::guard::require_usable;
use crate::analysis::expr::literals::{check_dict_lit, check_seq, SeqKind};
use crate::analysis::expr::methods_scalar::unbound_builtin_method;
use crate::analysis::expr::ops::{check_bin_op, check_compare, check_unary_op_ty};
use crate::analysis::expr::subscript::check_subscript;
use crate::analysis::narrowing::combine_facts;
use crate::syntax::ast::{BinOp, BoolOpKind, Expr, ExprKind, FStringPart, UnaryOp};
use crate::types::subtyping::{narrow_none, resolve_type};
use crate::types::typesys::{make_union, LiteralVal, TType};

/// Infer and validate the static type of an `Expr`, recording it in `ctx.expr_types`.
pub fn check_expr(expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let res = infer_expr(expr, ctx, expected);
    ctx.expr_types.insert(expr.id, res.clone());
    res
}

enum EvalTask<'a> { Eval(&'a Expr), DoUnary(&'a Expr, UnaryOp), DoBinary(&'a Expr, BinOp, &'a Expr) }

fn eval_bin_unary(root: &Expr, ctx: &mut CheckContext) -> TType
{
    let (mut tasks, mut vals) = (vec![EvalTask::Eval(root)], Vec::new());
    while let Some(task) = tasks.pop()
    {
        match task
        {
            EvalTask::Eval(e) => match &e.kind
            {
                ExprKind::Unary { op, operand } => { tasks.push(EvalTask::DoUnary(e, *op)); tasks.push(EvalTask::Eval(operand)); }
                ExprKind::Binary { op, left, right } => { tasks.push(EvalTask::DoBinary(e, *op, right)); tasks.push(EvalTask::Eval(right)); tasks.push(EvalTask::Eval(left)); }
                _ => vals.push(check_expr(e, ctx, None)),
            },
            EvalTask::DoUnary(e, op) =>
            {
                let op_t = vals.pop().unwrap_or(TType::Never);
                let res = check_unary_op_ty(op, &op_t, e, ctx);
                ctx.expr_types.insert(e.id, res.clone());
                vals.push(res);
            }
            EvalTask::DoBinary(e, op, right) =>
            {
                let (rt, lt) = (vals.pop().unwrap_or(TType::Never), vals.pop().unwrap_or(TType::Never));
                let res = check_bin_op(op, &lt, &rt, right, e, ctx);
                ctx.expr_types.insert(e.id, res.clone());
                vals.push(res);
            }
        }
    }
    vals.pop().unwrap_or(TType::Never)
}

fn infer_expr(expr: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let lit = expects_literal(expected, &ctx.type_env);
    match &expr.kind
    {
        ExprKind::NoneLit => TType::none(),
        ExprKind::Bool(b) => if lit { TType::Literal(LiteralVal::Bool(*b)) } else { TType::bool() },
        ExprKind::Int(s) => if lit { s.parse::<i128>().map(|n| TType::Literal(LiteralVal::Int(n))).unwrap_or_else(|_| TType::int()) } else { TType::int() },
        ExprKind::Float(_) => TType::float(), ExprKind::Complex(_) => TType::complex(),
        ExprKind::Str(s) => if lit { TType::Literal(LiteralVal::Str(s.clone())) } else { TType::str() },
        ExprKind::RawPyStr(_) => TType::str(), ExprKind::Bytes(b) => if lit { TType::Literal(LiteralVal::Bytes(b.clone())) } else { TType::bytes() },
        ExprKind::Name(id) => check_name(id, expr, ctx),
        ExprKind::FString { parts } =>
        {
            for p in parts { if let FStringPart::Interp { expr: sub, fmt_exprs, .. } = p { let st = check_expr(sub, ctx, None); crate::analysis::effects::invalidate_fstring_interp(&st, ctx); for fe in fmt_exprs { check_expr(fe, ctx, None); } } }
            TType::str()
        }
        ExprKind::Unary { op: op @ (UnaryOp::Neg | UnaryOp::Pos), operand } if lit =>
        {
            if let ExprKind::Int(s) = &operand.kind
            {
                let base_t = s.parse::<i128>().map(|n| TType::Literal(LiteralVal::Int(n))).unwrap_or_else(|_| TType::int());
                ctx.expr_types.insert(operand.id, base_t.clone());
                return if *op == UnaryOp::Pos { base_t } else { format!("-{s}").parse::<i128>().map(|n| TType::Literal(LiteralVal::Int(n))).unwrap_or_else(|_| TType::int()) };
            }
            eval_bin_unary(expr, ctx)
        }
        ExprKind::Unary { .. } | ExprKind::Binary { .. } => eval_bin_unary(expr, ctx),
        ExprKind::BoolOp { op, values } => check_boolop(*op, values, ctx, expected),
        ExprKind::Compare { left, ops, comparators } => check_compare(left, ops, comparators, expr, ctx),
        ExprKind::List(elts) => check_seq(SeqKind::List, elts, expr, ctx, expected),
        ExprKind::Set(elts) => check_seq(SeqKind::Set, elts, expr, ctx, expected),
        ExprKind::Tuple(elts) => check_seq(SeqKind::Tuple, elts, expr, ctx, expected),
        ExprKind::Dict(entries) => check_dict_lit(entries, expr, ctx, expected),
        ExprKind::ListComp { elt, generators } => check_comp(elt, generators, CompKind::List, ctx, expected),
        ExprKind::SetComp { elt, generators } => check_comp(elt, generators, CompKind::Set, ctx, expected),
        ExprKind::GeneratorExp { elt, generators } => check_comp(elt, generators, CompKind::Gen, ctx, expected),
        ExprKind::DictComp { key, value, generators } => check_dict_comp(key, value, generators, ctx, expected),
        ExprKind::Subscript { value, slice } => check_subscript(expr, value, slice, ctx),
        ExprKind::Slice { lower, upper, step } => { for p in [lower, upper, step].into_iter().flatten() { check_expr(p, ctx, None); } crate::analysis::builtins_types::slice_class_type() }
        ExprKind::Attribute { value, attr } => check_attr(value, attr, expr, ctx),
        ExprKind::Call { func, args, keywords } => check_call_and_post(expr, func, args, keywords, ctx, expected),
        ExprKind::IfExp { test, body, orelse } => check_ifexp(test, body, orelse, ctx, expected),
        ExprKind::Await(sub) => check_await(sub, expr, ctx, expected),
        ExprKind::Yield(v) => crate::analysis::decls::gen_check::check_yield(v.as_deref(), expr, ctx),
        ExprKind::YieldFrom(v) => crate::analysis::decls::gen_check::check_yield_from(v, expr, ctx),
        ExprKind::NamedExpr { target, value } => check_named_expr(target, value, expr, ctx),
        ExprKind::Lambda { params, body } => check_lambda(params, body, expr, ctx, expected),
        ExprKind::Starred(inner) => { let it = check_expr(inner, ctx, None); iter_elem_type(&it, inner, ctx) }
        ExprKind::Ellipsis => crate::analysis::builtins_types::ellipsis_class_type(),
    }
}

fn check_name(id: &str, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if FORBIDDEN_CALLS.contains(&id) { ctx.expr_error(expr, "TY301", format!("Forbidden dynamic reference '{id}'")); return TType::Never; }
    if ctx.in_func && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, id).is_none() && ctx.fn_local_decls.contains(id)
    { ctx.expr_error(expr, "TY202", format!("Local variable '{id}' referenced before declaration")); return TType::Never; }
    if !ctx.in_func && ctx.checking_top_level
    {
        let root = ctx.scopes.root();
        if ctx.scopes.lookup_local(root, id).is_some() && ctx.scopes.lookup_below(ctx.scope, root, id).is_none() && !ctx.runtime_defined.contains(id)
        { ctx.expr_error(expr, "TY202", format!("Identifier '{id}' used before its definition")); return TType::Never; }
    }
    if let Some(found) = ctx.lookup_var(id)
    {
        if ctx.flow.unassigned.contains(id) { ctx.expr_error(expr, "TY202", format!("Variable '{id}' may be unbound")); return TType::Never; }
        return found;
    }
    if let Some(builtin) = lookup_builtin_value(id) { return builtin; }
    if !ctx.scopes.is_undeclared_reported(ctx.scope, id)
    {
        ctx.scopes.mark_undeclared(if ctx.in_func { ctx.fn_scope } else { ctx.scope }, id);
        ctx.expr_error(expr, "TY202", format!("Undeclared identifier '{id}'"));
    }
    TType::Never
}

fn collect_walrus(root: &Expr, out: &mut std::collections::HashSet<String>)
{
    let mut stack = vec![root];
    while let Some(e) = stack.pop()
    {
        if let ExprKind::NamedExpr { target, .. } = &e.kind { out.insert(target.clone()); }
        crate::analysis::ast_walk::for_each_expr_child(e, false, &mut |c| stack.push(c));
    }
}

fn check_boolop(op: BoolOpKind, values: &[Expr], ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let (mut surviving, mut surviving_un, is_and) = (ctx.flow.facts.clone(), ctx.flow.unassigned.clone(), op == BoolOpKind::And);
    let (mut vts, mut cond_w) = (Vec::with_capacity(values.len()), std::collections::HashSet::new());
    for (idx, val) in values.iter().enumerate()
    {
        if idx > 0 { collect_walrus(val, &mut cond_w); }
        let step_start = ctx.flow.facts.clone();
        let vt = check_expr(val, ctx, expected);
        if idx + 1 < values.len() { crate::analysis::expr::runtime_checks::check_truthy(&vt, val, ctx); }
        vts.push(vt);
        surviving.retain_unmutated(&step_start, &ctx.flow.facts);
        surviving_un.extend(ctx.flow.unassigned.iter().cloned());
        if idx + 1 < values.len() { let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(val, ctx); ctx.flow.facts = combine_facts(&ctx.flow.facts, if is_and { &tf } else { &ef }); }
    }
    surviving_un.extend(cond_w);
    ctx.flow.facts = surviving; ctx.flow.unassigned = surviving_un;
    if !is_and && vts.len() > 1 { let last = vts.pop().unwrap(); let mut narrowed: Vec<TType> = vts.iter().map(|v| narrow_none(&resolve_type(v, &ctx.type_env), false)).collect(); narrowed.push(last); return make_union(narrowed); }
    make_union(vts)
}

fn check_attr(value: &Expr, attr: &str, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    if let ExprKind::Name(n) = &value.kind { if ctx.scopes.lookup(ctx.scope, n).is_none() { if let Some(m) = unbound_builtin_method(n, attr) { return m; } } }
    let raw = check_expr(value, ctx, None);
    let Some(obj_t) = require_usable(&raw, value, "access attribute on", ctx) else { return TType::Never; };
    resolve_attribute(&obj_t, attr, expr, ctx)
}

fn check_ifexp(test: &Expr, body: &Expr, orelse: &Expr, ctx: &mut CheckContext, expected: Option<&TType>) -> TType
{
    let tt = check_expr(test, ctx, None);
    crate::analysis::expr::runtime_checks::check_truthy(&tt, test, ctx);
    let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, ctx);
    let (mut prev, base_un) = (ctx.flow.facts.clone(), ctx.flow.unassigned.clone());
    let (mut wb, mut wo) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    collect_walrus(body, &mut wb); collect_walrus(orelse, &mut wo);
    let start_a = combine_facts(&prev, &tf);
    ctx.flow.facts = start_a.clone(); let t_a = check_expr(body, ctx, expected); let (end_a, un_a) = (ctx.flow.facts.clone(), ctx.flow.unassigned.clone());
    let start_b = combine_facts(&prev, &ef);
    ctx.flow.facts = start_b.clone(); ctx.flow.unassigned = base_un; let t_b = check_expr(orelse, ctx, expected); let (end_b, un_b) = (ctx.flow.facts.clone(), ctx.flow.unassigned.clone());
    prev.retain_unmutated(&start_a, &end_a); prev.retain_unmutated(&start_b, &end_b);
    let mut out_un: std::collections::HashSet<String> = un_a.union(&un_b).cloned().collect();
    out_un.extend(wb.symmetric_difference(&wo).cloned());
    ctx.flow.facts = prev; ctx.flow.unassigned = out_un;
    make_union(vec![t_a, t_b])
}
