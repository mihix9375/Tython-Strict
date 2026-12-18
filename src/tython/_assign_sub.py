"""Subscript assignment checking for Tython."""

import ast
from collections.abc import Callable

from tython._check_ctx import CheckContext
from tython._subscript_checker import check_sub_usable
from tython.narrowing import NarrowFacts, canonical_key, combine_facts
from tython.nodes import AssignStmt
from tython.subtyping import is_assignable
from tython.type_ops import format_type
from tython.typesys import INT_TYPE, DictType, ListType, TType, TypedDictShape

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def check_assign_subscript(
    target: ast.Subscript, stmt: AssignStmt, ctx: CheckContext, check_expr: ExprCheckFn
) -> CheckContext:
    """Check subscript assignment container[key] = value."""
    cont_t = check_sub_usable(target.value, ctx, check_expr, "subscript-assign")
    if cont_t is None:
        check_expr(stmt.value, ctx, None)
        return ctx
    idx_t = check_expr(target.slice, ctx, None)
    if isinstance(cont_t, ListType):
        if not is_assignable(idx_t, INT_TYPE, ctx.type_env):
            ctx.expr_error(target.slice, "TY204", "List index must be int")
        vt = check_expr(stmt.value, ctx, cont_t.elem)
        if not is_assignable(vt, cont_t.elem, ctx.type_env):
            ctx.expr_error(stmt.value, "TY204", f"List expects {format_type(cont_t.elem)!r}")
        return ctx
    if isinstance(cont_t, DictType):
        if not is_assignable(idx_t, cont_t.key, ctx.type_env):
            ctx.expr_error(target.slice, "TY204", "Dict key type mismatch")
        vt = check_expr(stmt.value, ctx, cont_t.value)
        if not is_assignable(vt, cont_t.value, ctx.type_env):
            ctx.expr_error(stmt.value, "TY204", f"Dict expects {format_type(cont_t.value)!r}")
        canon = canonical_key(target.slice) if isinstance(target.value, ast.Name) else None
        if isinstance(target.value, ast.Name) and canon is not None:
            fact = NarrowFacts(dict_keys={target.value.id: frozenset({canon})})
            return ctx.with_facts(combine_facts(ctx.facts, fact))
        return ctx
    if isinstance(cont_t, TypedDictShape):
        return _assign_shape_sub(cont_t, target, stmt, ctx, check_expr)
    check_expr(stmt.value, ctx, None)
    ctx.error(stmt.line, stmt.col, "TY204", f"Type {format_type(cont_t)!r} is immutable")
    return ctx


def _assign_shape_sub(
    shape: TypedDictShape,
    target: ast.Subscript,
    stmt: AssignStmt,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
) -> CheckContext:
    """Check TypedDictShape key assignment."""
    if not (isinstance(target.slice, ast.Constant) and isinstance(target.slice.value, str)):
        ctx.expr_error(target.slice, "TY207", "TypedDict key must be a string literal")
        check_expr(stmt.value, ctx, None)
        return ctx
    f_map = {f.name: f for f in shape.fields}
    key = target.slice.value
    if key not in f_map:
        ctx.expr_error(target.slice, "TY207", f"Unknown key {key!r}")
        check_expr(stmt.value, ctx, None)
        return ctx
    ft = f_map[key].type
    vt = check_expr(stmt.value, ctx, ft)
    if not is_assignable(vt, ft, ctx.type_env):
        ctx.expr_error(stmt.value, "TY204", f"Field {key!r} expects {format_type(ft)!r}")
    return ctx
