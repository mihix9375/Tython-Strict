//! Generator body detection, `yield` / `yield from` checking, and stub-body helpers (`#278`, `#284`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::effects::invalidate::invalidate_all_nl_gl;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::check::check_expr;
use crate::syntax::ast::{Expr, ExprKind, FStringPart, Stmt, StmtKind, SubscriptSlice};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

/// Active generator checking context inside a function containing `yield` / `yield from`.
#[derive(Debug, Clone)]
pub(crate) struct YieldCtx { pub yield_ty: TType, pub send_ty: TType, pub ret_ty: TType, pub is_async: bool }

/// Return `true` if `body` (skipping optional leading docstring) is a single `...` or `pass`.
pub(crate) fn is_stub_only_body(body: &[Stmt]) -> bool
{
    let has_doc = matches!(body.first().map(|s| &s.kind), Some(StmtKind::ExprStmt(e)) if matches!(&e.kind, ExprKind::Str(_) | ExprKind::RawPyStr(_)));
    let rest = if has_doc { &body[1..] } else { body };
    (has_doc && rest.is_empty()) || matches!(rest, [Stmt { kind: StmtKind::Pass, .. }] | [Stmt { kind: StmtKind::ExprStmt(Expr { kind: ExprKind::Ellipsis, .. }), .. }])
}

pub(crate) fn expr_has_yield(root: &Expr) -> bool
{
    let mut stack = vec![root];
    while let Some(e) = stack.pop()
    {
        match &e.kind
        {
            ExprKind::Yield(_) | ExprKind::YieldFrom(_) => return true,
            ExprKind::Lambda { .. } => {}
            ExprKind::FString { parts } =>
                for p in parts { if let FStringPart::Interp { expr: sub, fmt_exprs, .. } = p { stack.push(sub); stack.extend(fmt_exprs.iter()); } },
            ExprKind::Unary { operand, .. } | ExprKind::Await(operand) | ExprKind::Starred(operand)
            | ExprKind::Attribute { value: operand, .. } | ExprKind::NamedExpr { value: operand, .. } => stack.push(operand),
            ExprKind::Binary { left, right, .. } => { stack.push(left); stack.push(right); }
            ExprKind::BoolOp { values, .. } | ExprKind::List(values) | ExprKind::Set(values) | ExprKind::Tuple(values) =>
                stack.extend(values.iter()),
            ExprKind::Compare { left, comparators, .. } => { stack.push(left); stack.extend(comparators.iter()); }
            ExprKind::IfExp { test, body, orelse } => { stack.push(test); stack.push(body); stack.push(orelse); }
            ExprKind::Subscript { value, slice } =>
            {
                stack.push(value);
                match slice.as_ref()
                {
                    SubscriptSlice::Index(i) => stack.push(i),
                    SubscriptSlice::Slice { lower, upper, step } => stack.extend([lower, upper, step].into_iter().flatten().map(|x| x.as_ref())),
                }
            }
            ExprKind::Slice { lower, upper, step } => stack.extend([lower, upper, step].into_iter().flatten().map(|x| x.as_ref())),
            ExprKind::Call { func, args, keywords } => { stack.push(func); stack.extend(args.iter()); for (_, v) in keywords { stack.push(v); } }
            ExprKind::Dict(es) => for (k, v) in es { if let Some(ke) = k { stack.push(ke); } stack.push(v); },
            ExprKind::ListComp { .. } | ExprKind::SetComp { .. }
            | ExprKind::GeneratorExp { .. } | ExprKind::DictComp { .. } => {}
            _ => {}
        }
    }
    false
}

/// Return `true` if `stmts` directly contains `yield` or `yield from` (stopping at nested defs/classes/lambdas).
pub(crate) fn body_has_yield(stmts: &[Stmt]) -> bool
{
    let mut stack: Vec<&Stmt> = stmts.iter().collect();
    while let Some(s) = stack.pop()
    {
        if matches!(&s.kind, StmtKind::FuncDef { .. } | StmtKind::ClassDef { .. }) { continue; }
        let mut hit = false;
        crate::analysis::ast_walk::for_each_stmt_expr(s, &mut |e| if expr_has_yield(e) { hit = true; });
        if hit { return true; }
        crate::analysis::ast_walk::for_each_stmt_block(s, false, &mut |b| stack.extend(b.iter()));
    }
    false
}

/// Extract generator `(yield_ty, send_ty, ret_ty)` contract from declared return type.
pub(crate) fn extract_gen_spec(ret_t: &TType, is_async: bool, env: &TypeEnv) -> Option<YieldCtx>
{
    let res = resolve_type(ret_t, env);
    if is_async
    {
        return match res
        {
            TType::AsyncGenerator(g) => Some(YieldCtx { yield_ty: g.0, send_ty: g.1, ret_ty: TType::none(), is_async: true }),
            TType::AsyncIterator(y) | TType::AsyncIterable(y) => Some(YieldCtx { yield_ty: *y, send_ty: TType::none(), ret_ty: TType::none(), is_async: true }),
            TType::Unknown | TType::Error => Some(YieldCtx { yield_ty: res.clone(), send_ty: TType::Unknown, ret_ty: TType::none(), is_async: true }),
            _ => None,
        };
    }
    match res
    {
        TType::Generator(g) => Some(YieldCtx { yield_ty: g.0, send_ty: g.1, ret_ty: g.2, is_async: false }),
        TType::Iterator(y) | TType::Iterable(y) => Some(YieldCtx { yield_ty: *y, send_ty: TType::none(), ret_ty: TType::none(), is_async: false }),
        TType::Unknown | TType::Error => Some(YieldCtx { yield_ty: res.clone(), send_ty: TType::Unknown, ret_ty: TType::Unknown, is_async: false }),
        _ => None,
    }
}

/// Validate a generator function's return annotation and construct its `YieldCtx`.
pub(crate) fn prepare_gen_ctx(
    name: &str, span: Span, ret_t: &TType, has_ret_ann: bool, is_async: bool, ctx: &mut CheckContext,
) -> YieldCtx
{
    if let Some(yc) = extract_gen_spec(ret_t, is_async, &ctx.type_env) { return yc; }
    if has_ret_ann
    {
        let exp = if is_async { "AsyncIterator/AsyncIterable/AsyncGenerator" } else { "Iterator/Iterable/Generator" };
        ctx.span_error(span, "TY204", format!("Generator function '{name}' must return {exp}, got '{}'", format_type(ret_t)));
    }
    YieldCtx { yield_ty: TType::Error, send_ty: TType::Error, ret_ty: TType::Error, is_async }
}

/// Return `true` only if a sync generator declares `Generator[Y, S, R]` with a required non-`None` `R`.
pub(crate) fn gen_needs_return_check(ret_t: &TType, is_async: bool, env: &TypeEnv) -> bool
{
    if is_async { return false; }
    let TType::Generator(g) = resolve_type(ret_t, env) else { return false; };
    !matches!(resolve_type(&g.2, env), TType::Primitive(Primitive::None) | TType::Never | TType::Error | TType::Unknown)
}

fn invalidate_across_yield(ctx: &mut CheckContext)
{
    invalidate_all_nl_gl(ctx);
    let outer: Vec<String> = ctx.flow.facts.var_types_iter().map(|(v, _)| v.clone())
        .filter(|v| ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, v).is_none() && ctx.scopes.lookup(ctx.scope, v).is_none_or(|s| s.kind != crate::analysis::scope::SymbolKind::Const))
        .collect();
    for v in outer { ctx.flow.facts.invalidate_var(&v); for f in &mut ctx.loop_frames { f.written.insert(v.clone()); } }
}

/// Type-check `yield [value]` and invalidate narrowed outer/dict state across suspension.
pub(crate) fn check_yield(val: Option<&Expr>, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let Some(yc) = ctx.yield_ctx.clone() else { if let Some(v) = val { check_expr(v, ctx, None); } ctx.expr_error(expr, "TY204", "'yield' outside generator function"); return TType::Never; };
    let yt = match val { Some(v) => check_expr(v, ctx, Some(&yc.yield_ty)), None => TType::none() };
    if !ctx.in_unreachable && !matches!(yc.yield_ty, TType::Error) && !is_assignable(&yt, &yc.yield_ty, &ctx.type_env) { ctx.expr_error(val.unwrap_or(expr), "TY204", format!("Yielded type '{}' incompatible with '{}'", format_type(&yt), format_type(&yc.yield_ty))); }
    invalidate_across_yield(ctx);
    yc.send_ty
}

/// Return `true` if `root` contains `await` (stopping at nested lambdas).
pub(crate) fn expr_has_await(root: &Expr) -> bool
{
    let mut stack = vec![root];
    while let Some(e) = stack.pop()
    {
        if matches!(&e.kind, ExprKind::Await(_)) { return true; }
        crate::analysis::ast_walk::for_each_expr_child(e, false, &mut |c| stack.push(c));
    }
    false
}

/// Type-check `yield from expr` (forbidden in async generators) and invalidate narrowing.
pub(crate) fn check_yield_from(val: &Expr, expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let Some(yc) = ctx.yield_ctx.clone() else { check_expr(val, ctx, None); ctx.expr_error(expr, "TY204", "'yield from' outside generator function"); return TType::Never; };
    if yc.is_async { check_expr(val, ctx, None); ctx.expr_error(expr, "TY204", "'yield from' is not allowed inside async generator"); invalidate_across_yield(ctx); return TType::Never; }
    let vt = resolve_type(&check_expr(val, ctx, None), &ctx.type_env);
    let ret = if let TType::Generator(g) = vt
    {
        if !matches!(yc.yield_ty, TType::Error) && !is_assignable(&g.0, &yc.yield_ty, &ctx.type_env) { ctx.expr_error(val, "TY204", format!("'yield from' yields '{}', incompatible with '{}'", format_type(&g.0), format_type(&yc.yield_ty))); }
        if !matches!(yc.send_ty, TType::Error) && !is_assignable(&yc.send_ty, &g.1, &ctx.type_env) { ctx.expr_error(val, "TY204", format!("'yield from' expects send type '{}', got '{}'", format_type(&g.1), format_type(&yc.send_ty))); }
        g.2
    }
    else
    {
        let elem = iter_elem_type(&vt, val, ctx);
        if !matches!(yc.yield_ty, TType::Error) && !is_assignable(&elem, &yc.yield_ty, &ctx.type_env) { ctx.expr_error(val, "TY204", format!("'yield from' yields '{}', incompatible with '{}'", format_type(&elem), format_type(&yc.yield_ty))); }
        TType::none()
    };
    invalidate_across_yield(ctx);
    ret
}
