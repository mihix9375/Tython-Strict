//! Checking for `StmtKind::VarUnpack` (`#283`) and `StmtKind::AnnAssign` (`#280`).

use std::collections::BTreeSet;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::iter_elem_type;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::guard::report_type_mismatch;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::assign::assign_attr;
use crate::analysis::stmt::assign_sub::assign_subscript_val;
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, VarKind};
use crate::syntax::token::Span;
use crate::types::format::format_type_pair;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

/// Check `const a, b = ...` / `let (a, *rest) = ...` destructuring declarations (`#283`).
pub(super) fn check_var_unpack(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::VarUnpack { kind, target, value, is_private } = &stmt.kind else { return; };
    let val_t = resolve_type(&check_expr(value, ctx, None), &ctx.type_env);
    let mut seen = BTreeSet::new();
    bind_unpack_target(target, &val_t, value, *kind, *is_private, stmt.span, &mut seen, ctx);
}

#[allow(clippy::too_many_arguments)]
fn bind_unpack_target(
    target: &Expr, val_t: &TType, val_expr: &Expr, kind: VarKind, is_private: bool,
    span: Span, seen: &mut BTreeSet<String>, ctx: &mut CheckContext,
)
{
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            if !ctx.in_func { ctx.runtime_defined.insert(id.clone()); }
            let sk = if kind == VarKind::Const { SymbolKind::Const } else { SymbolKind::Let };
            if !seen.insert(id.clone())
                || !ctx.scopes.define(ctx.scope, Symbol::new(id, val_t.clone(), sk, target.span.line, target.span.col, is_private))
            {
                ctx.span_error(target.span, "TY101", format!("Duplicate variable '{id}' in scope"));
                return;
            }
            ctx.var_types.insert(target.id, val_t.clone());
            ctx.flow.facts.invalidate_var(id);
            ctx.flow.unassigned.remove(id);
            ctx.flow.fn_aliases.remove(id);
        }
        ExprKind::Starred(inner) => bind_unpack_target(inner, val_t, val_expr, kind, is_private, span, seen, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let elem_ts = compute_unpack_elems(elts, val_t, val_expr, span, ctx);
            for (sub, et) in elts.iter().zip(elem_ts.iter())
            {
                bind_unpack_target(sub, et, val_expr, kind, is_private, span, seen, ctx);
            }
        }
        _ => ctx.span_error(target.span, "TY204", "Invalid unpacking declaration target"),
    }
}

fn compute_unpack_elems(elts: &[Expr], val_t: &TType, val_expr: &Expr, span: Span, ctx: &mut CheckContext) -> Vec<TType>
{
    let res = resolve_type(val_t, &ctx.type_env);
    let star_i = elts.iter().position(|e| matches!(e.kind, ExprKind::Starred(_)));
    match &res
    {
        TType::Tuple { elems, variadic: false } => if let Some(si) = star_i
        {
            let min = elts.len() - 1;
            if elems.len() < min { ctx.span_error(span, "TY204", "Not enough values to unpack"); vec![TType::Never; elts.len()] }
            else
            {
                let mid_end = elems.len() - (min - si);
                let mut out = elems[..si].to_vec();
                out.push(TType::List(Box::new(if si == mid_end { TType::Never } else { make_union(elems[si..mid_end].to_vec()) })));
                out.extend(elems[mid_end..].iter().cloned());
                out
            }
        }
        else if elems.len() == elts.len() { elems.clone() }
        else { ctx.span_error(span, "TY204", format!("Expected {} values to unpack, got {}", elts.len(), elems.len())); vec![TType::Never; elts.len()] },
        TType::Never | TType::Error => vec![res; elts.len()],
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::DictView(e) =>
            elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(e.clone()) } else { (**e).clone() }).collect(),
        TType::Iterable(e) | TType::Iterator(e) =>
        {
            crate::analysis::effects::invalidate_iter(&res, val_expr, false, ctx);
            elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(e.clone()) } else { (**e).clone() }).collect()
        }
        TType::Generator(g) =>
        {
            crate::analysis::effects::invalidate_iter(&res, val_expr, false, ctx);
            elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(Box::new(g.0.clone())) } else { g.0.clone() }).collect()
        }
        TType::Tuple { elems, variadic: true } =>
        {
            let u = if elems.is_empty() { TType::Unknown } else { make_union(elems.clone()) };
            elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(Box::new(u.clone())) } else { u.clone() }).collect()
        }
        TType::Range => elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(Box::new(TType::int())) } else { TType::int() }).collect(),
        TType::Class(c) if crate::analysis::decls::namedtuple::namedtuple_elems(c).is_some() =>
            compute_unpack_elems(elts, &TType::Tuple { elems: crate::analysis::decls::namedtuple::namedtuple_elems(c).unwrap(), variadic: false }, val_expr, span, ctx),
        _ =>
        {
            let u = iter_elem_type(&res, val_expr, ctx);
            elts.iter().map(|s| if matches!(s.kind, ExprKind::Starred(_)) { TType::List(Box::new(u.clone())) } else { u.clone() }).collect()
        }
    }
}

/// Check `self.x: T = val` or `d[k]: T = val` annotated assignment (`#280`).
pub(super) fn check_ann_assign(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::AnnAssign { target, type_ann, value } = &stmt.kind else { return; };
    let empty_tp = BTreeSet::new();
    let ann_t = resolve_type_node(type_ann, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &empty_tp, None);
    ctx.var_types.insert(stmt.id, ann_t.clone());
    let Some(val) = value else { return; };
    let vt = check_expr(val, ctx, Some(&ann_t));
    if !is_assignable(&vt, &ann_t, &ctx.type_env)
    {
        let (sa, sb) = format_type_pair(&vt, &ann_t, &ctx.type_env, &ctx.filename);
        report_type_mismatch(val, &vt, &ann_t, format!("Cannot assign '{sa}' to '{sb}'"), ctx);
    }
    match &target.kind
    {
        ExprKind::Attribute { value: obj, attr } =>
        {
            if let Some(ref cls_id) = ctx.in_class
            {
                if matches!(&obj.kind, ExprKind::Name(n) if n == "self")
                {
                    if let Some(TType::Class(c)) = ctx.type_env.get(cls_id)
                    {
                        let b = crate::analysis::type_subst::collect_class_bundle(&TType::Class(c.clone()), &ctx.type_env);
                        if !b.attrs.contains_key(attr) && !b.properties.contains_key(attr)
                        {
                            ctx.span_error(target.span, "TY204", format!("Instance field '{attr}' must be declared at class level or in '__init__'"));
                            return;
                        }
                    }
                }
            }
            assign_attr(target, obj, attr, Err((&vt, val)), None, ctx);
        }
        ExprKind::Subscript { value: cont, slice } => assign_subscript_val(cont, slice, &vt, val, stmt.span, ctx),
        _ => ctx.span_error(target.span, "TY204", "Unsupported annotated assignment target"),
    }
}

/// Check `return [value]` for both regular functions and sync/async generators (`#278`).
pub(super) fn check_return(value: Option<&Expr>, stmt: &Stmt, ctx: &mut CheckContext)
{
    use crate::types::format::format_type;
    use crate::types::typesys::Primitive;
    let Some(ret) = ctx.ret_type.clone() else { ctx.span_error(stmt.span, "TY204", "'return' outside function"); return; };
    if let Some(yc) = ctx.yield_ctx.clone()
    {
        if yc.is_async { if let Some(ve) = value { check_expr(ve, ctx, None); ctx.expr_error(ve, "TY204", "'return' with value in async generator"); } return; }
        let ret_r = resolve_type(&yc.ret_ty, &ctx.type_env);
        let Some(ve) = value else { if !matches!(ret_r, TType::Primitive(Primitive::None) | TType::Unknown | TType::Error) { ctx.span_error(stmt.span, "TY204", format!("Missing return value; expected '{}'", format_type(&yc.ret_ty))); } return; };
        let vt = check_expr(ve, ctx, Some(&yc.ret_ty));
        if matches!(ret_r, TType::Primitive(Primitive::None)) { if !matches!(resolve_type(&vt, &ctx.type_env), TType::Primitive(Primitive::None) | TType::Never | TType::Error) { ctx.expr_error(ve, "TY204", "Generator returning None cannot return a value"); } return; }
        if !matches!(ret_r, TType::Error) && !is_assignable(&vt, &yc.ret_ty, &ctx.type_env) { ctx.expr_error(ve, "TY204", format!("Return type '{}' incompatible with '{}'", format_type(&vt), format_type(&yc.ret_ty))); }
        return;
    }
    let ret_res = resolve_type(&ret, &ctx.type_env);
    let Some(val_expr) = value else { if !matches!(ret_res, TType::Primitive(Primitive::None) | TType::Unknown | TType::Error) { ctx.span_error(stmt.span, "TY204", format!("Missing return value; expected '{}'", format_type(&ret))); } return; };
    let val_t = check_expr(val_expr, ctx, Some(&ret));
    if matches!(ret_res, TType::TypeGuard(_) | TType::TypeIs(_)) && is_assignable(&val_t, &TType::bool(), &ctx.type_env) { return; }
    if matches!(ret_res, TType::Primitive(Primitive::None)) { if !matches!(resolve_type(&val_t, &ctx.type_env), TType::Primitive(Primitive::None) | TType::Never | TType::Error) { ctx.expr_error(val_expr, "TY204", "Function returning None cannot return a value"); } return; }
    if !is_assignable(&val_t, &ret, &ctx.type_env) { let (sa, sb) = format_type_pair(&val_t, &ret, &ctx.type_env, &ctx.filename); report_type_mismatch(val_expr, &val_t, &ret, format!("Return type '{sa}' incompatible with '{sb}'"), ctx); }
}
