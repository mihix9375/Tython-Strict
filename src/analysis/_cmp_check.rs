//! Comparison, orderability, and membership checking helpers (`#84`, `#97`, `#108`).

use std::collections::BTreeSet;

use crate::analysis::_dc_extra::collect_compared_dc_fields;
use crate::analysis::_dunder_ops::{check_order_dunder, dunder_arity_ok};
use crate::analysis::_ops_check::{check_usable, flatten_members, is_num, widen_literal};
use crate::analysis::_order_check_ext::refresh_cls_for_order;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{CmpOp, Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

fn is_ord_num(t: &TType) -> bool { is_num(t) || matches!(t, TType::Primitive(Primitive::Bool)) }

/// Return `true` if two widened types support ordering (`#127`, `#128`, `#129`, `#181`).
pub(crate) fn can_order_pair(lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    can_order_pair_inner(lt, rt, env, &mut BTreeSet::new())
}

fn can_order_pair_inner(lt: &TType, rt: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let lw = widen_literal(&resolve_type(lt, env));
    let rw = widen_literal(&resolve_type(rt, env));
    if is_ord_num(&lw) && is_ord_num(&rw) { return true; }
    if lw == rw && matches!(lw, TType::Primitive(p) if p != Primitive::None) { return true; }
    match (&lw, &rw)
    {
        (TType::Set(_), TType::Set(_)) => true,
        (TType::List(a), TType::List(b)) | (TType::Sequence(a), TType::Sequence(b)) => can_order_pair_inner(a, b, env, seen),
        (TType::Tuple { elems: a, .. }, TType::Tuple { elems: b, .. }) =>
            a.is_empty() || b.is_empty() || a.iter().zip(b.iter()).all(|(x, y)| can_order_pair_inner(x, y, env, seen)),
        (TType::TypeVar { name: a, bound: ba }, TType::TypeVar { name: b, bound: bb }) =>
            a == b || matches!((ba.as_deref(), bb.as_deref()), (Some(x), Some(y)) if can_order_pair_inner(x, y, env, seen)),
        (TType::Class(c1), TType::Class(c2)) =>
        {
            let (c1r, c2r) = (refresh_cls_for_order(c1, env), refresh_cls_for_order(c2, env));
            if c1r.is_ordered && c1r.name == c2r.name
            {
                let pair_key = format!("{}:{:?}:{:?}", c1r.name, c1r.type_args, c2r.type_args);
                if !seen.insert(pair_key.clone()) { return true; }
                let (mut f1s, mut f2s) = (Vec::new(), Vec::new());
                collect_compared_dc_fields(&c1r, env, &mut BTreeSet::new(), &mut f1s);
                collect_compared_dc_fields(&c2r, env, &mut BTreeSet::new(), &mut f2s);
                let ok = f1s.len() == f2s.len() && f1s.iter().zip(&f2s).all(|(a, b)| can_order_pair_inner(a, b, env, seen));
                seen.remove(&pair_key);
                return ok;
            }
            check_order_dunder(CmpOp::Lt, &lw, &rw, env) || check_order_dunder(CmpOp::LtE, &lw, &rw, env)
        }
        (TType::Interface(_), TType::Interface(_)) | (TType::Class(_), TType::Interface(_)) | (TType::Interface(_), TType::Class(_)) =>
            check_order_dunder(CmpOp::Lt, &lw, &rw, env) || check_order_dunder(CmpOp::LtE, &lw, &rw, env),
        _ => false,
    }
}

/// Return `true` if all members of `ty` are mutually orderable (e.g., for `sorted`/`min`/`max`).
pub(crate) fn is_self_orderable(ty: &TType, env: &TypeEnv) -> bool
{
    is_self_orderable_inner(ty, env, &mut BTreeSet::new())
}

fn is_self_orderable_inner(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let res = resolve_type(ty, env);
    if matches!(res, TType::Never) { return true; }
    let mems = flatten_members(&res);
    if mems.iter().any(|m| matches!(resolve_type(m, env), TType::Unknown | TType::Primitive(Primitive::None))) { return false; }
    for (i, a) in mems.iter().enumerate()
    {
        for b in &mems[i..] { if !can_order_pair_inner(a, b, env, seen) { return false; } }
    }
    true
}

/// Type-check comparison chains (`==`, `!=`, `<`, `<=`, `>`, `>=`, `is`, `is not`, `in`, `not in`).
pub(crate) fn check_compare(left: &Expr, ops: &[CmpOp], comparators: &[Expr], expr: &Expr, ctx: &mut CheckContext) -> TType
{
    let mut prev_t = check_expr(left, ctx, None);
    for (op, comp) in ops.iter().zip(comparators.iter())
    {
        let comp_t = check_expr(comp, ctx, None);
        if matches!(op, CmpOp::Lt | CmpOp::LtE | CmpOp::Gt | CmpOp::GtE)
        {
            if let (Some(lr), Some(rr)) = (check_usable(&prev_t, expr, ctx, "compare"), check_usable(&comp_t, comp, ctx, "compare"))
            {
                let ok = flatten_members(&lr).iter().all(|lm| flatten_members(&rr).iter().all(|rm|
                    can_order_pair(lm, rm, &ctx.type_env) || check_order_dunder(*op, lm, rm, &ctx.type_env)
                ));
                if !ok { ctx.expr_error(expr, "TY204", format!("Cannot compare '{}' and '{}'", format_type(&lr), format_type(&rr))); }
            }
        }
        else if matches!(op, CmpOp::In | CmpOp::NotIn) { check_membership(&prev_t, &comp_t, comp, expr, ctx); }
        else if matches!(op, CmpOp::Eq | CmpOp::NotEq)
        {
            crate::analysis::_order_check::check_member_order(&prev_t, "__eq__", expr.span, ctx);
            crate::analysis::_order_check::check_member_order(&comp_t, "__eq__", expr.span, ctx);
            if *op == CmpOp::NotEq
            {
                crate::analysis::_order_check::check_member_order(&prev_t, "__ne__", expr.span, ctx);
                crate::analysis::_order_check::check_member_order(&comp_t, "__ne__", expr.span, ctx);
            }
        }
        prev_t = comp_t;
    }
    TType::bool()
}

fn check_membership(lhs_t: &TType, rhs_t: &TType, comp: &Expr, expr: &Expr, ctx: &mut CheckContext)
{
    let Some(rr) = check_usable(rhs_t, comp, ctx, "check membership in") else { return; };
    let lr = widen_literal(&resolve_type(lhs_t, &ctx.type_env));
    for m in flatten_members(&rr)
    {
        match widen_literal(&m)
        {
            TType::Never => {}
            TType::Primitive(Primitive::Str) =>
            {
                if !matches!(lr, TType::Never | TType::Unknown)
                    && !flatten_members(&lr).iter().all(|x| matches!(widen_literal(x), TType::Primitive(Primitive::Str)))
                {
                    ctx.expr_error(expr, "TY204", format!("'in <str>' requires str left operand, got '{}'", format_type(&lr)));
                }
            }
            TType::Primitive(Primitive::Bytes) =>
            {
                if !matches!(lr, TType::Never | TType::Unknown)
                    && !flatten_members(&lr).iter().all(|x| matches!(widen_literal(x), TType::Primitive(Primitive::Int | Primitive::Bytes)))
                {
                    ctx.expr_error(expr, "TY204", format!("'in <bytes>' requires int or bytes left operand, got '{}'", format_type(&lr)));
                }
            }
            TType::List(_) | TType::Set(_) | TType::Sequence(_) | TType::Dict(_, _) | TType::Mapping(_) | TType::Tuple { .. }
            | TType::TypedDict(_) | TType::Range | TType::Iterable(_)
            | TType::Iterator(_) | TType::DictView(_) => {}
            nom @ (TType::Class(_) | TType::Interface(_)) =>
            {
                let b = collect_class_bundle(&nom, &ctx.type_env);
                if let Some(m) = b.methods.get("__contains__")
                {
                    crate::analysis::_order_check::check_member_order(&nom, "__contains__", expr.span, ctx);
                    let s = strip_self_for(m, b.static_methods.contains("__contains__"));
                    if !dunder_arity_ok(&s, 1) { ctx.expr_error(expr, "TY204", format!("'{}' __contains__ must accept 1 argument", format_type(&nom))); }
                    else if !s.any_params && !matches!(lr, TType::Never | TType::Unknown)
                    {
                        if let Some(p0) = s.params.first()
                        {
                            if !is_assignable(&lr, &p0.ty, &ctx.type_env) { ctx.expr_error(expr, "TY204", format!("Operand '{}' incompatible with __contains__ parameter '{}'", format_type(&lr), format_type(&p0.ty))); }
                        }
                    }
                }
                else if !b.methods.contains_key("__iter__") { ctx.expr_error(comp, "TY204", format!("Type '{}' does not support membership check", format_type(&nom))); }
            }
            other =>
            {
                ctx.expr_error(comp, "TY204", format!("Type '{}' does not support membership check", format_type(&other)));
            }
        }
    }
}

/// Return `true` only if calling `func` cannot remove keys from an active `dict` (`#106`).
pub(crate) fn is_key_preserving_call(func: &Expr, keywords: &[(Option<String>, Expr)], ctx: &CheckContext) -> bool
{
    match &func.kind
    {
        ExprKind::Name(n) if ctx.scopes.lookup(ctx.scope, n).is_none() =>
        {
            if EXCEPTION_NAMES.contains(&n.as_str()) { return true; }
            if matches!(n.as_str(), "sorted" | "min" | "max") { return keywords.is_empty(); }
            matches!(n.as_str(), "print" | "len" | "str" | "repr" | "int" | "float" | "bool" | "bytes"
                | "abs" | "round" | "ord" | "chr" | "id" | "hash" | "isinstance" | "issubclass"
                | "callable" | "any" | "all" | "list" | "tuple" | "set" | "dict" | "iter" | "reversed"
                | "enumerate" | "zip" | "range" | "pow" | "divmod" | "input" | "type")
        }
        ExprKind::Attribute { value, attr } =>
        {
            let Some(rt) = ctx.expr_types.get(&value.id) else { return false; };
            match resolve_type(rt, &ctx.type_env)
            {
                TType::Primitive(Primitive::Str | Primitive::Bytes) | TType::Range
                | TType::Tuple { .. } | TType::Set(_) => true,
                TType::List(_) => attr != "sort" || keywords.is_empty(),
                TType::Dict(_, _) | TType::TypedDict(_) => matches!(attr.as_str(), "get" | "keys" | "values" | "items" | "copy" | "update"),
                TType::Module(m) => matches!(m.name.as_str(), "math" | "re" | "json" | "datetime"),
                _ => false,
            }
        }
        _ => false,
    }
}
