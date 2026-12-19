//! User-defined dunder operator dispatch (`#161`, `#128`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::type_subst::collect_class_bundle;
use crate::syntax::ast::{BinOp, CmpOp, Expr, UnaryOp};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{FuncType, TType};

fn binop_dunders(op: BinOp) -> Option<(&'static str, &'static str)>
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

fn unfold_ret(ret: TType, recv: &TType) -> TType
{
    match (recv, &ret)
    {
        (TType::Class(c), TType::TypeRef(r)) if r == &c.name => recv.clone(),
        _ => ret,
    }
}

fn lookup_dunder(ty: &TType, name: &str, env: &TypeEnv) -> Option<FuncType>
{
    if !matches!(ty, TType::Class(_) | TType::Interface(_)) { return None; }
    let b = collect_class_bundle(ty, env);
    b.methods.get(name).map(|m| strip_self_for(m, b.static_methods.contains(name)))
}

/// Dispatch binary operator to user-defined forward/reflected dunder methods (`#161`).
pub(crate) fn check_binop_dunder(
    op: BinOp, lt: &TType, rt: &TType, expr: &Expr, ctx: &mut CheckContext,
) -> Option<TType>
{
    let (fwd, rev) = binop_dunders(op)?;
    if let Some(m) = lookup_dunder(lt, fwd, &ctx.type_env)
    {
        if let Some(p0) = m.params.first()
        {
            if is_assignable(rt, &p0.ty, &ctx.type_env) { return Some(unfold_ret(*m.ret, lt)); }
        }
        if let Some(rm) = lookup_dunder(rt, rev, &ctx.type_env)
        {
            if rm.params.first().is_some_and(|p0| is_assignable(lt, &p0.ty, &ctx.type_env))
            {
                return Some(unfold_ret(*rm.ret, rt));
            }
        }
        if let Some(p0) = m.params.first()
        {
            ctx.expr_error(expr, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(rt), format_type(&p0.ty)));
            return Some(TType::Never);
        }
    }
    if let Some(rm) = lookup_dunder(rt, rev, &ctx.type_env)
    {
        if let Some(p0) = rm.params.first()
        {
            if is_assignable(lt, &p0.ty, &ctx.type_env) { return Some(unfold_ret(*rm.ret, rt)); }
            ctx.expr_error(expr, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(lt), format_type(&p0.ty)));
            return Some(TType::Never);
        }
    }
    None
}

/// Dispatch unary operator (`-`, `+`, `~`) to user-defined dunder methods (`#161`).
pub(crate) fn check_unary_dunder(op: UnaryOp, operand_t: &TType, env: &TypeEnv) -> Option<TType>
{
    let dunder = match op
    {
        UnaryOp::Neg => "__neg__",
        UnaryOp::Pos => "__pos__",
        UnaryOp::BitNot => "__invert__",
        UnaryOp::Not => return None,
    };
    let m = lookup_dunder(operand_t, dunder, env)?;
    Some(unfold_ret(*m.ret, operand_t))
}

/// Check whether two nominal types support ordering comparison via dunders or `@dataclass(order=True)` (`#128`).
pub(crate) fn check_order_dunder(op: CmpOp, lt: &TType, rt: &TType, env: &TypeEnv) -> bool
{
    let (fwd, rev) = match op
    {
        CmpOp::Lt => ("__lt__", "__gt__"),
        CmpOp::LtE => ("__le__", "__ge__"),
        CmpOp::Gt => ("__gt__", "__lt__"),
        CmpOp::GtE => ("__ge__", "__le__"),
        _ => return false,
    };
    if let (TType::Class(c1), TType::Class(c2)) = (lt, rt)
    {
        if c1.is_ordered && c1.name == c2.name { return true; }
    }
    if let Some(m) = lookup_dunder(lt, fwd, env)
    {
        if m.params.first().is_some_and(|p0| is_assignable(rt, &p0.ty, env)) { return true; }
    }
    if let Some(rm) = lookup_dunder(rt, rev, env)
    {
        if rm.params.first().is_some_and(|p0| is_assignable(lt, &p0.ty, env)) { return true; }
    }
    false
}

/// Return `true` if `ty` (or a class/interface in `env`) defines `__len__`.
pub(crate) fn has_user_len(ty: &TType, env: &TypeEnv) -> bool
{
    lookup_dunder(ty, "__len__", env).is_some()
}

/// Resolve `obj[idx]` via user-defined `__getitem__` (`#161`).
pub(crate) fn check_getitem_dunder(val_t: &TType, idx_t: &TType, idx_expr: &Expr, ctx: &mut CheckContext) -> Option<TType>
{
    let res = resolve_type(val_t, &ctx.type_env);
    let m = lookup_dunder(&res, "__getitem__", &ctx.type_env)?;
    if let Some(p0) = m.params.first()
    {
        if !is_assignable(idx_t, &p0.ty, &ctx.type_env)
        {
            ctx.expr_error(idx_expr, "TY204", format!("Index type '{}' incompatible with '{}'", format_type(idx_t), format_type(&p0.ty)));
        }
    }
    Some(unfold_ret(*m.ret, &res))
}
