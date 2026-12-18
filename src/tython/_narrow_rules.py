"""Comparison and isinstance narrowing rules for tython.narrowing."""

import ast
from collections.abc import Callable

from tython.subtyping import is_assignable, narrow_none, resolve_type
from tython.type_ops import make_union
from tython.typesys import NEVER_TYPE, LiteralType, TType, UnionType, UnknownType


def canonical_key(expr: ast.expr) -> str | None:
    """Return a canonical key string for simple dict lookup expressions."""
    if isinstance(expr, ast.Constant) and isinstance(expr.value, (str, int, bool)):
        return f"lit:{type(expr.value).__name__}:{expr.value!r}"
    if isinstance(expr, ast.Name):
        return f"name:{expr.id}"
    return None


def narrow_isinstance(
    call: ast.Call,
    lookup_var: Callable[[str], TType | None],
    resolve_cls: Callable[[ast.expr], TType | None],
    type_env: dict[str, TType],
) -> tuple[dict[str, TType], dict[str, TType]]:
    """Return (then_var_types, else_var_types) from isinstance(var, TypeOrTuple)."""
    if (
        not isinstance(call.func, ast.Name)
        or call.func.id != "isinstance"
        or len(call.args) != 2
        or not isinstance(call.args[0], ast.Name)
    ):
        return {}, {}
    var_name = call.args[0].id
    cur = lookup_var(var_name)
    if cur is None:
        return {}, {}
    target = resolve_cls(call.args[1])
    if target is None:
        return {}, {}
    cur_res = resolve_type(cur, type_env)
    pos = filter_type(cur_res, target, type_env, keep=True)
    neg = filter_type(cur_res, target, type_env, keep=False)
    return {var_name: pos}, {var_name: neg}


def filter_type(cur: TType, target: TType, env: dict[str, TType], keep: bool) -> TType:
    """Narrow cur by keeping or removing types matching target."""
    if isinstance(cur, UnknownType):
        return target if keep else cur
    if isinstance(cur, UnionType):
        return make_union(*(filter_type(m, target, env, keep) for m in cur.members))
    if isinstance(target, UnionType):
        if keep:
            return make_union(*(filter_type(cur, m, env, True) for m in target.members))
        res = cur
        for m in target.members:
            res = filter_type(res, m, env, False)
        return res
    if keep:
        if is_assignable(cur, target, env):
            return cur
        if is_assignable(target, cur, env):
            return target
        return NEVER_TYPE
    return NEVER_TYPE if is_assignable(cur, target, env) else cur


def narrow_compare_parts(
    cmp: ast.Compare,
    lookup_var: Callable[[str], TType | None],
    type_env: dict[str, TType],
) -> tuple[
    dict[str, TType], dict[str, TType], dict[str, frozenset[str]], dict[str, frozenset[str]]
]:
    """Return (then_vt, else_vt, then_dk, else_dk) from a single comparison."""
    op = cmp.ops[0]
    left, right = cmp.left, cmp.comparators[0]
    if isinstance(op, (ast.In, ast.NotIn)) and isinstance(right, ast.Name):
        key = canonical_key(left)
        if key is None:
            return {}, {}, {}, {}
        dk = {right.id: frozenset({key})}
        return ({}, {}, dk, {}) if isinstance(op, ast.In) else ({}, {}, {}, dk)

    pair = _extract_name_const(left, right)
    if pair is None:
        return {}, {}, {}, {}
    var_name, val = pair
    cur = lookup_var(var_name)
    if cur is None:
        return {}, {}, {}, {}
    cur_res = resolve_type(cur, type_env)

    if val is None and isinstance(op, (ast.Is, ast.IsNot, ast.Eq, ast.NotEq)):
        is_eq = isinstance(op, (ast.Is, ast.Eq))
        then_t = narrow_none(cur_res, keep_none=is_eq)
        else_t = narrow_none(cur_res, keep_none=not is_eq)
        return {var_name: then_t}, {var_name: else_t}, {}, {}

    if isinstance(val, (int, str, bool)) and isinstance(op, (ast.Eq, ast.NotEq)):
        lit = LiteralType(val)
        pos = filter_type(cur_res, lit, type_env, keep=True)
        if pos == NEVER_TYPE and is_assignable(lit, cur_res, type_env):
            pos = lit
        neg = filter_type(cur_res, lit, type_env, keep=False)
        if neg == NEVER_TYPE and not isinstance(cur_res, LiteralType):
            neg = cur_res
        if isinstance(op, ast.Eq):
            return {var_name: pos}, {var_name: neg}, {}, {}
        return {var_name: neg}, {var_name: pos}, {}, {}
    return {}, {}, {}, {}


def _extract_name_const(left: ast.expr, right: ast.expr) -> tuple[str, object] | None:
    """Extract (var_name, literal_or_None) from 'x OP const' or 'const OP x'."""
    if (
        isinstance(left, ast.Name)
        and isinstance(right, ast.Constant)
        and (right.value is None or isinstance(right.value, (int, str, bool)))
    ):
        return left.id, right.value
    if (
        isinstance(right, ast.Name)
        and isinstance(left, ast.Constant)
        and (left.value is None or isinstance(left.value, (int, str, bool)))
    ):
        return right.id, left.value
    return None
