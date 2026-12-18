"""Subscript and slice expression and assignment checking for Tython."""

import ast
from collections.abc import Callable

from tython._check_ctx import CheckContext
from tython._ops_checker import widen_literal
from tython.narrowing import canonical_key
from tython.subtyping import is_assignable, resolve_type
from tython.type_ops import format_type, make_union
from tython.typesys import (
    BYTES_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    DictType,
    ListType,
    NeverType,
    TType,
    TupleType,
    TypedDictShape,
    UnionType,
    UnknownType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def check_sub_usable(
    expr: ast.expr, ctx: CheckContext, check_expr: ExprCheckFn, desc: str
) -> TType | None:
    """Resolve subscript receiver type and reject Never, Unknown, or None."""
    t = widen_literal(resolve_type(check_expr(expr, ctx, None), ctx.type_env))
    if isinstance(t, NeverType):
        return None
    if isinstance(t, UnknownType):
        ctx.expr_error(expr, "TY205", f"Cannot {desc} 'unknown' without narrowing")
        return None
    if t == NONE_TYPE or (isinstance(t, UnionType) and NONE_TYPE in t.members):
        ctx.expr_error(expr, "TY206", f"Cannot {desc} possibly None {format_type(t)!r}")
        return None
    return t


def check_subscript(node: ast.Subscript, ctx: CheckContext, check_expr: ExprCheckFn) -> TType:
    """Type-check indexing and slicing with safe dict and TypedDictShape enforcement."""
    val_t = check_sub_usable(node.value, ctx, check_expr, "index")
    if val_t is None:
        return NEVER_TYPE
    if isinstance(node.slice, ast.Slice):
        return _check_slice(val_t, node.slice, node, ctx, check_expr)
    idx_t = check_expr(node.slice, ctx, None)
    if isinstance(val_t, ListType):
        if not is_assignable(idx_t, INT_TYPE, ctx.type_env):
            ctx.expr_error(node.slice, "TY204", f"List index must be int, got {format_type(idx_t)}")
        return val_t.elem
    if val_t == STR_TYPE:
        if not is_assignable(idx_t, INT_TYPE, ctx.type_env):
            ctx.expr_error(node.slice, "TY204", f"str index must be int, got {format_type(idx_t)}")
        return STR_TYPE
    if val_t == BYTES_TYPE:
        if not is_assignable(idx_t, INT_TYPE, ctx.type_env):
            ctx.expr_error(node.slice, "TY204", f"bytes index must be int: {format_type(idx_t)}")
        return INT_TYPE
    if isinstance(val_t, TupleType):
        return _check_tuple_index(val_t, node.slice, idx_t, ctx)
    if isinstance(val_t, DictType):
        if not is_assignable(idx_t, val_t.key, ctx.type_env):
            ctx.expr_error(node.slice, "TY204", f"Dict key type {format_type(idx_t)!r} mismatch")
        if not _is_key_narrowed(node.value, node.slice, ctx):
            ctx.expr_error(node, "TY207", "Unsafe dict indexing; use .get() or check 'key in d'")
        return val_t.value
    if isinstance(val_t, TypedDictShape):
        return _check_shape_index(val_t, node.value, node.slice, node, ctx)
    ctx.expr_error(node, "TY204", f"Type {format_type(val_t)!r} is not subscriptable")
    return UNKNOWN_TYPE


def _check_slice(
    val_t: TType, slc: ast.Slice, node: ast.AST, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Validate slice indices and return sliced container type."""
    for part in (slc.lower, slc.upper, slc.step):
        if part is not None:
            pt = check_expr(part, ctx, INT_TYPE)
            if not is_assignable(pt, INT_TYPE, ctx.type_env):
                ctx.expr_error(part, "TY204", f"Slice bound must be int, got {format_type(pt)}")
    if isinstance(val_t, ListType) or val_t in (STR_TYPE, BYTES_TYPE):
        return val_t
    if isinstance(val_t, TupleType):
        if val_t.variadic:
            return val_t
        return TupleType((make_union(*val_t.elems),), variadic=True) if val_t.elems else val_t
    ctx.expr_error(node, "TY204", f"Type {format_type(val_t)!r} does not support slicing")
    return UNKNOWN_TYPE


def _check_tuple_index(
    val_t: TupleType, idx_node: ast.expr, idx_t: TType, ctx: CheckContext
) -> TType:
    """Check tuple integer indexing."""
    if not is_assignable(idx_t, INT_TYPE, ctx.type_env):
        ctx.expr_error(idx_node, "TY204", f"Tuple index must be int, got {format_type(idx_t)}")
        return UNKNOWN_TYPE
    if val_t.variadic:
        return val_t.elems[0] if val_t.elems else UNKNOWN_TYPE
    is_int_lit = (
        isinstance(idx_node, ast.Constant)
        and isinstance(idx_node.value, int)
        and not isinstance(idx_node.value, bool)
    )
    if is_int_lit:
        idx = int(idx_node.value)  # type: ignore[arg-type]
        if -len(val_t.elems) <= idx < len(val_t.elems):
            return val_t.elems[idx]
        ctx.expr_error(idx_node, "TY204", f"Tuple index {idx} out of range")
        return UNKNOWN_TYPE
    return make_union(*val_t.elems) if val_t.elems else UNKNOWN_TYPE


def _is_key_narrowed(container: ast.expr, key_expr: ast.expr, ctx: CheckContext) -> bool:
    """Return True if key_expr is known to be present in container via narrowing."""
    if not isinstance(container, ast.Name):
        return False
    canon = canonical_key(key_expr)
    return canon is not None and canon in ctx.facts.dict_keys.get(container.id, frozenset())


def _check_shape_index(
    shape: TypedDictShape, container: ast.expr, key_expr: ast.expr, node: ast.AST, ctx: CheckContext
) -> TType:
    """Check TypedDictShape indexing with required/optional key and narrowing checks."""
    if not (isinstance(key_expr, ast.Constant) and isinstance(key_expr.value, str)):
        ctx.expr_error(key_expr, "TY207", "TypedDict index key must be a string literal")
        return NEVER_TYPE
    key = key_expr.value
    f_map = {f.name: f for f in shape.fields}
    if key not in f_map:
        ctx.expr_error(key_expr, "TY207", f"Unknown key {key!r} on {shape.name or 'dict shape'}")
        return NEVER_TYPE
    spec = f_map[key]
    if not spec.required and not _is_key_narrowed(container, key_expr, ctx):
        msg = f"Optional key {key!r} may be missing; use .get() or check '{key} in ...'"
        ctx.expr_error(node, "TY207", msg)
    return spec.type
