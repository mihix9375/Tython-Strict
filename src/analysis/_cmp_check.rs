//! Comparison, orderability, and membership checking helpers (`#84`, `#97`, `#108`).

use crate::analysis::_dunder_ops::check_order_dunder;
use crate::analysis::_ops_check::{check_usable, flatten_members, is_num, widen_literal};
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{collect_class_bundle, collect_class_members};
use crate::syntax::ast::{CmpOp, Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

fn is_ord_num(t: &TType) -> bool { is_num(t) || matches!(t, TType::Primitive(Primitive::Bool)) }

/// Return `true` if two widened types support ordering (`#127`, `#128`, `#129`).
pub(crate) fn can_order_pair(lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    let lw = widen_literal(&resolve_type(lt, env));
    let rw = widen_literal(&resolve_type(rt, env));
    if is_ord_num(&lw) && is_ord_num(&rw) { return true; }
    if lw == rw && matches!(lw, TType::Primitive(p) if p != Primitive::None) { return true; }
    match (&lw, &rw)
    {
        (TType::Set(_), TType::Set(_)) => true,
        (TType::List(a), TType::List(b)) | (TType::Sequence(a), TType::Sequence(b)) => can_order_pair(a, b, env),
        (TType::Tuple { elems: a, .. }, TType::Tuple { elems: b, .. }) =>
            a.is_empty() || b.is_empty() || a.iter().zip(b.iter()).all(|(x, y)| can_order_pair(x, y, env)),
        (TType::TypeVar { name: a, bound: ba }, TType::TypeVar { name: b, bound: bb }) =>
            a == b || matches!((ba.as_deref(), bb.as_deref()), (Some(x), Some(y)) if can_order_pair(x, y, env)),
        (TType::Class(c1), TType::Class(c2)) =>
        {
            if c1.is_ordered && c1.name == c2.name { return true; }
            let b1 = collect_class_bundle(&lw, env);
            let b2 = collect_class_bundle(&rw, env);
            ["__lt__", "__le__", "__gt__", "__ge__"].iter().any(|d| b1.methods.contains_key(*d) || b2.methods.contains_key(*d))
        }
        (TType::Interface(_), TType::Interface(_)) | (TType::Class(_), TType::Interface(_)) | (TType::Interface(_), TType::Class(_)) =>
        {
            let b1 = collect_class_bundle(&lw, env);
            let b2 = collect_class_bundle(&rw, env);
            ["__lt__", "__le__", "__gt__", "__ge__"].iter().any(|d| b1.methods.contains_key(*d) || b2.methods.contains_key(*d))
        }
        _ => false,
    }
}

/// Return `true` if all members of `ty` are mutually orderable (e.g., for `sorted`/`min`/`max`).
pub(crate) fn is_self_orderable(ty: &TType, env: &TypeEnv) -> bool
{
    let res = resolve_type(ty, env);
    if matches!(res, TType::Never) { return true; }
    let mems = flatten_members(&res);
    if mems.iter().any(|m| matches!(m, TType::Unknown | TType::Primitive(Primitive::None))) { return false; }
    for (i, a) in mems.iter().enumerate()
    {
        for b in &mems[i..]
        {
            if !can_order_pair(a, b, env) { return false; }
        }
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
        else if matches!(op, CmpOp::In | CmpOp::NotIn)
        {
            check_membership(&prev_t, &comp_t, comp, expr, ctx);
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
                let (_, methods) = collect_class_members(&nom, &ctx.type_env);
                if !methods.contains_key("__contains__") && !methods.contains_key("__iter__")
                {
                    ctx.expr_error(comp, "TY204", format!("Type '{}' does not support membership check", format_type(&nom)));
                }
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
                | TType::Tuple { .. } | TType::List(_) | TType::Set(_) => true,
                TType::Dict(_, _) | TType::TypedDict(_) => matches!(attr.as_str(), "get" | "keys" | "values" | "items" | "copy" | "update"),
                TType::Module(m) => matches!(m.name.as_str(), "math" | "re" | "json" | "datetime"),
                _ => false,
            }
        }
        _ => false,
    }
}
