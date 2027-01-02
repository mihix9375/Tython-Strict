//! Comparison, orderability, and membership checking helpers (`#84`, `#97`, `#108`, `#127`).

use std::collections::BTreeSet;

use crate::analysis::decls::dataclass::{collect_compared_dc_fields, refresh_cls_for_order};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::{check_order_dunder, dunder_arity_ok};
use crate::analysis::expr::guard::require_usable;
use crate::analysis::expr::ops::{flatten_members, widen_literal};
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{CmpOp, Expr};
use crate::types::format::{format_type, format_type_pair};
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{Primitive, TType};

fn is_ord_num(t: &TType) -> bool { crate::types::query::is_orderable_numeric(t) }

/// Return `true` if two widened types support ordering (for `sorted`/`min`/`max`, `#127`, `#128`, `#129`, `#181`).
pub(crate) fn can_order_pair(lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    can_order_op(None, lt, rt, env)
}

/// Return `true` if two types support ordering under `op` (`None` accepts `__lt__` or `__le__`; `Some(op)` checks exact dunder).
pub(crate) fn can_order_op(op: Option<CmpOp>, lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    can_order_op_inner(op, lt, rt, env, &mut BTreeSet::new())
}

fn can_order_op_inner(op: Option<CmpOp>, lt: &TType, rt: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let unwrap = |t: &TType| match widen_literal(&resolve_type(t, env))
    {
        TType::TypeVar { bound: Some(b), .. } => widen_literal(&resolve_type(&b, env)),
        TType::Class(c) if c.base_types.iter().any(|bt| matches!(bt, TType::Primitive(_))) => c.base_types.iter().find(|bt| matches!(bt, TType::Primitive(_))).cloned().unwrap(),
        o => o,
    };
    let (lw, rw) = (unwrap(lt), unwrap(rt));
    if is_ord_num(&lw) && is_ord_num(&rw) { return true; }
    if lw == rw && matches!(lw, TType::Primitive(p) if p != Primitive::None) { return true; }
    match (&lw, &rw)
    {
        (TType::Set(_), TType::Set(_)) => true,
        (TType::List(a), TType::List(b)) | (TType::Sequence(a), TType::Sequence(b)) => can_order_op_inner(None, a, b, env, seen),
        (TType::Tuple { elems: a, .. }, TType::Tuple { elems: b, .. }) =>
            a.is_empty() || b.is_empty() || a.iter().zip(b.iter()).all(|(x, y)| can_order_op_inner(None, x, y, env, seen)),
        (TType::TypeVar { name: a, bound: ba }, TType::TypeVar { name: b, bound: bb }) =>
            a == b || matches!((ba.as_deref(), bb.as_deref()), (Some(x), Some(y)) if can_order_op_inner(op, x, y, env, seen)),
        (TType::Class(c1), TType::Class(c2)) =>
        {
            let (c1r, c2r) = (refresh_cls_for_order(c1, env), refresh_cls_for_order(c2, env));
            if c1r.is_ordered && c1r.def_id == c2r.def_id
            {
                let pair_key = format!("{}:{:?}:{:?}", c1r.def_id, c1r.type_args, c2r.type_args);
                if !seen.insert(pair_key.clone()) { return true; }
                let (mut f1s, mut f2s) = (Vec::new(), Vec::new());
                collect_compared_dc_fields(&c1r, env, &mut BTreeSet::new(), &mut f1s);
                collect_compared_dc_fields(&c2r, env, &mut BTreeSet::new(), &mut f2s);
                let ok = f1s.len() == f2s.len() && f1s.iter().zip(&f2s).all(|(a, b)| can_order_op_inner(None, a, b, env, seen));
                seen.remove(&pair_key);
                return ok;
            }
            match op
            {
                Some(exact) => check_order_dunder(exact, &lw, &rw, env),
                None => check_order_dunder(CmpOp::Lt, &lw, &rw, env) || check_order_dunder(CmpOp::LtE, &lw, &rw, env),
            }
        }
        (TType::Interface(_), TType::Interface(_)) | (TType::Class(_), TType::Interface(_)) | (TType::Interface(_), TType::Class(_)) =>
            match op
            {
                Some(exact) => check_order_dunder(exact, &lw, &rw, env),
                None => check_order_dunder(CmpOp::Lt, &lw, &rw, env) || check_order_dunder(CmpOp::LtE, &lw, &rw, env),
            },
        _ => false,
    }
}

/// Return `true` if all members of `ty` are mutually orderable (e.g., for `sorted`/`min`/`max`).
pub(crate) fn is_self_orderable(ty: &TType, env: &TypeEnv) -> bool
{
    let res = resolve_type(ty, env);
    if matches!(res, TType::Never | TType::Error) { return true; }
    let mems = flatten_members(&res);
    if mems.iter().any(|m| matches!(resolve_type(m, env), TType::Unknown | TType::Primitive(Primitive::None))) { return false; }
    let mut seen = BTreeSet::new();
    for (i, a) in mems.iter().enumerate()
    {
        for b in &mems[i..] { if !can_order_op_inner(None, a, b, env, &mut seen) { return false; } }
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
            if let (Some(lr), Some(rr)) = (require_usable(&prev_t, expr, "compare", ctx), require_usable(&comp_t, comp, "compare", ctx))
            {
                let (fwd, rev) = match op { CmpOp::Lt => ("__lt__", "__gt__"), CmpOp::LtE => ("__le__", "__ge__"), CmpOp::Gt => ("__gt__", "__lt__"), _ => ("__ge__", "__le__") };
                let ok = flatten_members(&lr).iter().all(|lm| flatten_members(&rr).iter().all(|rm|
                    can_order_op(Some(*op), lm, rm, &ctx.type_env)
                ));
                if !ok { let (sa, sb) = format_type_pair(&lr, &rr, &ctx.type_env, &ctx.filename); ctx.expr_error(expr, "TY204", format!("Cannot compare '{sa}' and '{sb}'")); }
                crate::analysis::dep_order::check_member_order(&lr, fwd, expr.span, ctx);
                crate::analysis::dep_order::check_member_order(&rr, rev, expr.span, ctx);
                crate::analysis::effects::invalidate_dunders(&lr, &[fwd], ctx);
                crate::analysis::effects::invalidate_dunders(&rr, &[rev], ctx);
            }
        }
        else if matches!(op, CmpOp::In | CmpOp::NotIn) { check_membership(&prev_t, &comp_t, comp, expr, ctx); }
        else if matches!(op, CmpOp::Eq | CmpOp::NotEq)
        {
            crate::analysis::dep_order::check_member_order(&prev_t, "__eq__", expr.span, ctx);
            crate::analysis::dep_order::check_member_order(&comp_t, "__eq__", expr.span, ctx);
            if *op == CmpOp::NotEq
            {
                crate::analysis::dep_order::check_member_order(&prev_t, "__ne__", expr.span, ctx);
                crate::analysis::dep_order::check_member_order(&comp_t, "__ne__", expr.span, ctx);
            }
            let eq_ds: &[&str] = if *op == CmpOp::Eq { &["__eq__"] } else { &["__ne__", "__eq__"] };
            crate::analysis::effects::invalidate_nested_dunders(&prev_t, eq_ds, ctx);
            crate::analysis::effects::invalidate_nested_dunders(&comp_t, eq_ds, ctx);
        }
        prev_t = comp_t;
    }
    TType::bool()
}

fn check_membership(lhs_t: &TType, rhs_t: &TType, comp: &Expr, expr: &Expr, ctx: &mut CheckContext)
{
    let Some(rr) = require_usable(rhs_t, comp, "check membership in", ctx) else { return; };
    let lr = widen_literal(&resolve_type(lhs_t, &ctx.type_env));
    for m in flatten_members(&rr)
    {
        match widen_literal(&m)
        {
            TType::Never | TType::Error => {}
            TType::Primitive(Primitive::Str) =>
            {
                if !matches!(lr, TType::Never | TType::Error | TType::Unknown)
                    && !flatten_members(&lr).iter().all(|x| matches!(widen_literal(x), TType::Primitive(Primitive::Str)))
                {
                    ctx.expr_error(expr, "TY204", format!("'in <str>' requires str left operand, got '{}'", format_type(&lr)));
                }
            }
            TType::Primitive(Primitive::Bytes) =>
            {
                if !matches!(lr, TType::Never | TType::Error | TType::Unknown)
                    && !flatten_members(&lr).iter().all(|x| matches!(widen_literal(x), TType::Primitive(Primitive::Int | Primitive::Bytes)))
                {
                    ctx.expr_error(expr, "TY204", format!("'in <bytes>' requires int or bytes left operand, got '{}'", format_type(&lr)));
                }
            }
            TType::Set(_) | TType::Dict(_, _) | TType::Mapping(_) | TType::TypedDict(_) =>
                crate::analysis::effects::invalidate_nested_dunders(&lr, &["__hash__", "__eq__"], ctx),
            TType::List(_) | TType::Sequence(_) | TType::Tuple { .. } =>
                { crate::analysis::effects::invalidate_nested_dunders(&lr, &["__eq__"], ctx); crate::analysis::effects::invalidate_nested_dunders(&m, &["__eq__"], ctx); }
            TType::Range | TType::DictView(_) => {}
            TType::Iterable(_) | TType::Iterator(_) | TType::Generator(_) =>
                crate::analysis::effects::invalidate_iter(&m, comp, false, ctx),
            TType::Type(inner) if matches!(resolve_type(&inner, &ctx.type_env), TType::Class(c) if c.enum_members.is_some()) => {}
            TType::Class(c) if c.is_enum_flag => {}
            nom @ (TType::Class(_) | TType::Interface(_)) =>
            {
                let b = collect_class_bundle(&nom, &ctx.type_env);
                if let Some(m) = b.methods.get("__contains__")
                {
                    crate::analysis::dep_order::check_member_order(&nom, "__contains__", expr.span, ctx);
                    crate::analysis::effects::invalidate_member(&nom, "__contains__", ctx);
                    let s = strip_self_for(m, b.static_methods.contains("__contains__"));
                    if !dunder_arity_ok(&s, 1) { ctx.expr_error(expr, "TY204", format!("'{}' __contains__ must accept 1 argument", format_type(&nom))); }
                    else if !s.any_params && !matches!(lr, TType::Never | TType::Error | TType::Unknown)
                    {
                        if let Some(p0) = s.params.first()
                        {
                            if !is_assignable(&lr, &p0.ty, &ctx.type_env) { ctx.expr_error(expr, "TY204", format!("Operand '{}' incompatible with __contains__ parameter '{}'", format_type(&lr), format_type(&p0.ty))); }
                        }
                    }
                }
                else if !b.methods.contains_key("__iter__") { ctx.expr_error(comp, "TY204", format!("Type '{}' does not support membership check", format_type(&nom))); }
                else { crate::analysis::effects::invalidate_iter(&nom, comp, false, ctx); }
            }
            other => ctx.expr_error(comp, "TY204", format!("Type '{}' does not support membership check", format_type(&other))),
        }
    }
}
