//! Unified user-defined dunder operator dispatch (`#161`, `#128`, `#188`, `#199`, `#236`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::type_subst::{collect_class_bundle, find_private_owner};
use crate::syntax::ast::{BinOp, CmpOp, Expr, UnaryOp};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{FuncType, ParamKind, TType};

pub(crate) fn binop_dunders(op: BinOp) -> Option<(&'static str, &'static str)>
{
    match op
    {
        BinOp::Add => Some(("__add__", "__radd__")),
        BinOp::Sub => Some(("__sub__", "__rsub__")),
        BinOp::Mult => Some(("__mul__", "__rmul__")),
        BinOp::Div => Some(("__truediv__", "__rtruediv__")),
        BinOp::FloorDiv => Some(("__floordiv__", "__rfloordiv__")),
        BinOp::Mod => Some(("__mod__", "__rmod__")),
        BinOp::Pow => Some(("__pow__", "__rpow__")),
        BinOp::BitAnd => Some(("__and__", "__rand__")),
        BinOp::BitOr => Some(("__or__", "__ror__")),
        BinOp::BitXor => Some(("__xor__", "__rxor__")),
        BinOp::LShift => Some(("__lshift__", "__rlshift__")),
        BinOp::RShift => Some(("__rshift__", "__rrshift__")),
        BinOp::MatMult => Some(("__matmul__", "__rmatmul__")),
    }
}

fn aug_dunder_name(op: BinOp) -> &'static str
{
    match op
    {
        BinOp::Add => "__iadd__", BinOp::Sub => "__isub__", BinOp::Mult => "__imul__",
        BinOp::Div => "__itruediv__", BinOp::FloorDiv => "__ifloordiv__", BinOp::Mod => "__imod__",
        BinOp::Pow => "__ipow__", BinOp::BitAnd => "__iand__", BinOp::BitOr => "__ior__",
        BinOp::BitXor => "__ixor__", BinOp::LShift => "__ilshift__", BinOp::RShift => "__irshift__",
        BinOp::MatMult => "__imatmul__",
    }
}

fn unfold_ret(ret: TType, recv: &TType) -> TType
{
    match recv { TType::Class(c) => crate::types::unfold::unfold_self_type(&ret, recv, &c.name), _ => ret }
}

pub(crate) fn lookup_dunder(ty: &TType, name: &str, env: &TypeEnv) -> Option<FuncType>
{
    if !matches!(ty, TType::Class(_) | TType::Interface(_)) { return None; }
    let b = collect_class_bundle(ty, env);
    b.methods.get(name).map(|m| strip_self_for(m, b.static_methods.contains(name)))
}

/// Return `true` if dunder method `m` accepts `expected` positional arguments (`#236`).
pub(crate) fn dunder_arity_ok(m: &FuncType, expected: usize) -> bool
{
    if m.any_params { return true; }
    let min_req = m.params.iter().filter(|p| !p.has_default && matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).count();
    let max_pos = if m.params.iter().any(|p| p.kind == ParamKind::VarArgs) { usize::MAX } else { m.params.iter().filter(|p| matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).count() };
    let req_kw = m.params.iter().any(|p| !p.has_default && p.kind == ParamKind::KwOnly);
    min_req <= expected && expected <= max_pos && !req_kw
}

/// Unified dunder invocation: checks privacy (`TY211`), lookup, dep order, invalidation, arity, args, and return type.
pub(crate) fn invoke_dunder(
    recv: &TType, name: &str, arg_ts: &[&TType], err_node: &Expr, ctx: &mut CheckContext,
) -> Option<TType>
{
    let res = resolve_type(recv, &ctx.type_env);
    if let TType::Class(c) = &res { if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, &ctx.type_env) { let mark = ctx.diagnostics.len(); let rets: Option<Vec<TType>> = vars.into_iter().map(|v| invoke_dunder(&TType::Class(v), name, arg_ts, err_node, ctx)).collect(); crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); return rets.map(crate::types::typesys::make_union); } }
    let m = lookup_dunder(&res, name, &ctx.type_env)?;
    if let TType::Class(_) = &res
    {
        if let Some((ow_id, ow_name)) = find_private_owner(&res, name, &ctx.type_env)
        {
            if ctx.in_class.as_deref() != Some(ow_id.as_str())
            {
                ctx.expr_error(err_node, "TY211", format!("Member '{name}' is private to class '{ow_name}'"));
            }
        }
    }
    crate::analysis::dep_order::check_member_order(&res, name, err_node.span, ctx);
    crate::analysis::effects::invalidate_member(&res, name, ctx);
    if !m.overloads.is_empty()
    {
        for ov in &m.overloads { if dunder_arity_ok(ov, arg_ts.len()) && arg_ts.iter().zip(ov.params.iter()).all(|(at, p)| is_assignable(at, &p.ty, &ctx.type_env)) { return Some(unfold_ret((*ov.ret).clone(), &res)); } }
        ctx.expr_error(err_node, "TY204", format!("No overload of '{}' {name} matches argument types", format_type(&res)));
        return Some(TType::Never);
    }
    if !dunder_arity_ok(&m, arg_ts.len())
    {
        ctx.expr_error(err_node, "TY204", format!("'{}' {name} must accept {} argument(s)", format_type(&res), arg_ts.len()));
        return Some(TType::Never);
    }
    for (at, p) in arg_ts.iter().zip(m.params.iter())
    {
        if !is_assignable(at, &p.ty, &ctx.type_env)
        {
            ctx.expr_error(err_node, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(at), format_type(&p.ty)));
            return Some(TType::Never);
        }
    }
    Some(unfold_ret(*m.ret, &res))
}

/// Dispatch augmented assignment (`+=`, `-=`, etc.) to in-place dunder (`__iadd__`, ...) first (`#199`).
pub(crate) fn check_aug_dunder(op: BinOp, lt: &TType, rt: &TType, expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    invoke_dunder(lt, aug_dunder_name(op), &[rt], expr, ctx)
}

/// Dispatch binary operator to user-defined forward/reflected dunder methods (`#161`).
pub(crate) fn check_binop_dunder(op: BinOp, lt: &TType, rt: &TType, expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    let (fwd, rev) = binop_dunders(op)?;
    if let TType::Class(c) = lt { if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, &ctx.type_env) { let mark = ctx.diagnostics.len(); let rets: Option<Vec<TType>> = vars.into_iter().map(|v| check_binop_dunder(op, &TType::Class(v), rt, expr, ctx)).collect(); crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); return rets.map(crate::types::typesys::make_union); } }
    if let Some(m) = lookup_dunder(lt, fwd, &ctx.type_env)
    {
        crate::analysis::dep_order::check_member_order(lt, fwd, expr.span, ctx);
        crate::analysis::effects::invalidate_member(lt, fwd, ctx);
        if !dunder_arity_ok(&m, 1) { ctx.expr_error(expr, "TY204", format!("Method '{fwd}' must accept 1 argument")); return Some(TType::Never); }
        if m.params.first().is_some_and(|p0| is_assignable(rt, &p0.ty, &ctx.type_env)) { return Some(unfold_ret(*m.ret, lt)); }
        if let Some(rm) = lookup_dunder(rt, rev, &ctx.type_env)
        {
            crate::analysis::dep_order::check_member_order(rt, rev, expr.span, ctx);
            crate::analysis::effects::invalidate_member(rt, rev, ctx);
            if dunder_arity_ok(&rm, 1) && rm.params.first().is_some_and(|p0| is_assignable(lt, &p0.ty, &ctx.type_env)) { return Some(unfold_ret(*rm.ret, rt)); }
        }
        if let Some(p0) = m.params.first() { ctx.expr_error(expr, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(rt), format_type(&p0.ty))); return Some(TType::Never); }
    }
    if lookup_dunder(rt, rev, &ctx.type_env).is_some()
    {
        return invoke_dunder(rt, rev, &[lt], expr, ctx);
    }
    None
}

/// Dispatch unary operator (`-`, `+`, `~`) to user-defined dunder methods (`#161`).
pub(crate) fn check_unary_dunder(op: UnaryOp, operand_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    let dunder = match op { UnaryOp::Neg => "__neg__", UnaryOp::Pos => "__pos__", UnaryOp::BitNot => "__invert__", UnaryOp::Not => return None };
    invoke_dunder(operand_t, dunder, &[], expr, ctx)
}

/// Check whether two nominal types support ordering comparison via dunders or `@dataclass(order=True)` (`#128`).
pub(crate) fn check_order_dunder(op: CmpOp, lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    let (fwd, rev) = match op
    {
        CmpOp::Lt => ("__lt__", "__gt__"), CmpOp::LtE => ("__le__", "__ge__"),
        CmpOp::Gt => ("__gt__", "__lt__"), CmpOp::GtE => ("__ge__", "__le__"),
        _ => return false,
    };
    if let (TType::Class(c1), TType::Class(c2)) = (lt, rt)
    {
        let c1r = crate::analysis::decls::dataclass::refresh_cls_for_order(c1, env);
        if c1r.is_ordered && c1r.def_id == c2.def_id { return crate::analysis::expr::cmp::can_order_pair(lt, rt, env); }
    }
    if let Some(m) = lookup_dunder(lt, fwd, env)
    {
        if dunder_arity_ok(&m, 1) && m.params.first().is_some_and(|p0| is_assignable(rt, &p0.ty, env)) { return true; }
    }
    if let Some(rm) = lookup_dunder(rt, rev, env)
    {
        if dunder_arity_ok(&rm, 1) && rm.params.first().is_some_and(|p0| is_assignable(lt, &p0.ty, env)) { return true; }
    }
    false
}

/// Validate user-defined `__len__` signature and return type (`#183`, `#188`).
pub(crate) fn check_user_len(ty: &TType, arg_expr: &Expr, ctx: &mut CheckContext) -> bool
{
    let Some(ret) = invoke_dunder(ty, "__len__", &[], arg_expr, ctx) else { return false; };
    if !matches!(ret, TType::Never) && !is_assignable(&ret, &TType::int(), &ctx.type_env)
    {
        ctx.expr_error(arg_expr, "TY204", format!("'{}' __len__ must return int, got '{}'", format_type(ty), format_type(&ret)));
    }
    true
}

/// Resolve `obj[idx]` via user-defined `__getitem__` (`#161`, `#188`).
pub(crate) fn check_getitem_dunder(val_t: &TType, idx_t: &TType, idx_expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    invoke_dunder(val_t, "__getitem__", &[idx_t], idx_expr, ctx)
}

/// Validate `obj[idx] = val` via user-defined `__setitem__`.
pub(crate) fn check_setitem_dunder(val_t: &TType, idx_t: &TType, rhs_t: &TType, err_node: &Expr, ctx: &mut CheckContext) -> bool
{
    invoke_dunder(val_t, "__setitem__", &[idx_t, rhs_t], err_node, ctx).is_some()
}
