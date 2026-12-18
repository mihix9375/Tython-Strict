"""Unary, binary, and comparison expression checking for Tython."""

import ast
from collections.abc import Callable

from tython._check_ctx import CheckContext
from tython.subtyping import resolve_type
from tython.type_ops import format_type, make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    FLOAT_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    ListType,
    LiteralType,
    NeverType,
    PrimitiveType,
    SetType,
    TType,
    TupleType,
    UnionType,
    UnknownType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def widen_literal(t: TType) -> TType:
    """Widen LiteralType to its underlying primitive type for operator checks."""
    if isinstance(t, LiteralType):
        if isinstance(t.value, bool):
            return BOOL_TYPE
        if isinstance(t.value, int):
            return INT_TYPE
        return STR_TYPE
    return t


def _check_usable(t: TType, node: ast.AST, ctx: CheckContext, op_desc: str) -> TType | None:
    """Return resolved type if not Never/Unknown/None, else emit TY205/TY206 and return None."""
    res = resolve_type(t, ctx.type_env)
    if isinstance(res, NeverType):
        return None
    if isinstance(res, UnknownType):
        ctx.expr_error(node, "TY205", f"Cannot {op_desc} value of type 'unknown' without narrowing")
        return None
    if res == NONE_TYPE or (isinstance(res, UnionType) and NONE_TYPE in res.members):
        ctx.expr_error(node, "TY206", f"Cannot {op_desc} possibly None type {format_type(res)!r}")
        return None
    return res


def check_unary_op(node: ast.UnaryOp, ctx: CheckContext, check_expr: ExprCheckFn) -> TType:
    """Type-check unary operators (+, -, ~, not)."""
    op_t = check_expr(node.operand, ctx, None)
    if isinstance(node.op, ast.Not):
        return BOOL_TYPE
    res = _check_usable(op_t, node, ctx, "apply unary operator to")
    if res is None:
        return NEVER_TYPE
    w = widen_literal(res)
    if isinstance(node.op, ast.Invert):
        if w == INT_TYPE:
            return INT_TYPE
        ctx.expr_error(node, "TY204", f"Unary '~' requires int, got {format_type(res)!r}")
        return NEVER_TYPE
    if w in (INT_TYPE, FLOAT_TYPE):
        return w
    ctx.expr_error(node, "TY204", f"Unary operator invalid for {format_type(res)!r}")
    return NEVER_TYPE


def check_bin_op(
    op: ast.operator, left_t: TType, right_t: TType, node: ast.AST, ctx: CheckContext
) -> TType:
    """Type-check a binary operation given operand types."""
    lr = _check_usable(left_t, node, ctx, "apply binary operator to")
    rr = _check_usable(right_t, node, ctx, "apply binary operator to")
    if lr is None or rr is None:
        return NEVER_TYPE
    lt, rt = widen_literal(lr), widen_literal(rr)
    if isinstance(op, ast.Div):
        if lt in (INT_TYPE, FLOAT_TYPE) and rt in (INT_TYPE, FLOAT_TYPE):
            return FLOAT_TYPE
    elif isinstance(op, (ast.Sub, ast.FloorDiv, ast.Mod, ast.Pow)):
        if lt == INT_TYPE and rt == INT_TYPE:
            return INT_TYPE
        if lt in (INT_TYPE, FLOAT_TYPE) and rt in (INT_TYPE, FLOAT_TYPE):
            return FLOAT_TYPE
    elif isinstance(op, ast.Add):
        res = _check_add(lt, rt)
        if res is not None:
            return res
    elif isinstance(op, ast.Mult):
        res = _check_mult(lt, rt)
        if res is not None:
            return res
    elif isinstance(op, (ast.BitAnd, ast.BitOr, ast.BitXor)):
        if lt == INT_TYPE and rt == INT_TYPE:
            return INT_TYPE
        if isinstance(lt, SetType) and isinstance(rt, SetType):
            return SetType(lt.elem if lt.elem == rt.elem else make_union(lt.elem, rt.elem))
    elif isinstance(op, (ast.LShift, ast.RShift)) and lt == INT_TYPE and rt == INT_TYPE:
        return INT_TYPE
    ctx.expr_error(
        node, "TY204",
        f"Unsupported operand types {format_type(lr)!r} and {format_type(rr)!r}",
    )
    return NEVER_TYPE


def _check_add(lt: TType, rt: TType) -> TType | None:
    """Check '+' operator types."""
    if lt == INT_TYPE and rt == INT_TYPE:
        return INT_TYPE
    if lt in (INT_TYPE, FLOAT_TYPE) and rt in (INT_TYPE, FLOAT_TYPE):
        return FLOAT_TYPE
    if lt == STR_TYPE and rt == STR_TYPE:
        return STR_TYPE
    if lt == BYTES_TYPE and rt == BYTES_TYPE:
        return BYTES_TYPE
    if isinstance(lt, ListType) and isinstance(rt, ListType):
        return ListType(lt.elem if lt.elem == rt.elem else make_union(lt.elem, rt.elem))
    if (
        isinstance(lt, TupleType)
        and isinstance(rt, TupleType)
        and not lt.variadic
        and not rt.variadic
    ):
        return TupleType(lt.elems + rt.elems)
    return None


def _check_mult(lt: TType, rt: TType) -> TType | None:
    """Check '*' operator types."""
    if lt == INT_TYPE and rt == INT_TYPE:
        return INT_TYPE
    if lt in (INT_TYPE, FLOAT_TYPE) and rt in (INT_TYPE, FLOAT_TYPE):
        return FLOAT_TYPE
    if (lt == STR_TYPE and rt == INT_TYPE) or (lt == INT_TYPE and rt == STR_TYPE):
        return STR_TYPE
    if (lt == BYTES_TYPE and rt == INT_TYPE) or (lt == INT_TYPE and rt == BYTES_TYPE):
        return BYTES_TYPE
    if isinstance(lt, ListType) and rt == INT_TYPE:
        return lt
    if lt == INT_TYPE and isinstance(rt, ListType):
        return rt
    return None


def check_compare(node: ast.Compare, ctx: CheckContext, check_expr: ExprCheckFn) -> TType:
    """Type-check comparison chains (==, !=, <, <=, >, >=, is, is not, in, not in)."""
    prev_t = check_expr(node.left, ctx, None)
    for op, comp in zip(node.ops, node.comparators, strict=True):
        comp_t = check_expr(comp, ctx, None)
        if isinstance(op, (ast.Lt, ast.LtE, ast.Gt, ast.GtE)):
            lr = _check_usable(prev_t, node, ctx, "compare")
            rr = _check_usable(comp_t, comp, ctx, "compare")
            if lr is not None and rr is not None:
                lw, rw = widen_literal(lr), widen_literal(rr)
                num = (INT_TYPE, FLOAT_TYPE)
                if not ((lw in num and rw in num) or (lw == rw and isinstance(lw, PrimitiveType))):
                    ctx.expr_error(
                        node, "TY204",
                        f"Cannot compare {format_type(lr)!r} and {format_type(rr)!r}",
                    )
        elif isinstance(op, (ast.In, ast.NotIn)):
            _check_usable(comp_t, comp, ctx, "check membership in")
        prev_t = comp_t
    return BOOL_TYPE
