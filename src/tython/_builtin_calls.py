"""Special built-in calls and dict.get() checking for Tython."""

import ast
from collections.abc import Callable

from tython._builtin_types import resolve_type_expr
from tython._check_ctx import CheckContext
from tython._ops_checker import widen_literal
from tython.subtyping import is_assignable, resolve_type
from tython.type_ops import format_type, make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    DictType,
    ListType,
    NeverType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    UnionType,
    UnknownType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def check_special_builtin(
    name: str,
    node: ast.Call,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    expected: TType | None,
) -> TType | None:
    """Handle special built-ins: isinstance, len, range, enumerate, zip, empty containers."""
    if name == "isinstance":
        if len(node.args) != 2 or node.keywords:
            ctx.expr_error(node, "TY204", "isinstance() requires exactly 2 positional arguments")
            return BOOL_TYPE
        check_expr(node.args[0], ctx, None)
        if resolve_type_expr(node.args[1], ctx) is None and not _is_imported(node.args[1], ctx):
            ctx.expr_error(node.args[1], "TY204", "Invalid type argument to isinstance()")
        return BOOL_TYPE
    if name == "len":
        return _check_len(node, ctx, check_expr)
    if name == "range":
        for a in node.args:
            at = check_expr(a, ctx, INT_TYPE)
            if not is_assignable(at, INT_TYPE, ctx.type_env):
                ctx.expr_error(a, "TY204", f"range() arg must be int, got {format_type(at)!r}")
        if not 1 <= len(node.args) <= 3:
            ctx.expr_error(node, "TY204", "range() expects 1 to 3 arguments")
        return ListType(INT_TYPE)
    if name in ("enumerate", "sorted", "reversed"):
        if not node.args:
            ctx.expr_error(node, "TY204", f"{name}() requires an iterable argument")
            return ListType(UNKNOWN_TYPE)
        elem = iter_elem_type(check_expr(node.args[0], ctx, None), ctx, node.args[0])
        for a in node.args[1:]:
            check_expr(a, ctx, None)
        return ListType(TupleType((INT_TYPE, elem))) if name == "enumerate" else ListType(elem)
    if name == "zip":
        elems = [iter_elem_type(check_expr(a, ctx, None), ctx, a) for a in node.args]
        return ListType(TupleType(tuple(elems)))
    if name in ("any", "all"):
        if len(node.args) != 1:
            ctx.expr_error(node, "TY204", f"{name}() takes exactly 1 argument")
        else:
            iter_elem_type(check_expr(node.args[0], ctx, None), ctx, node.args[0])
        return BOOL_TYPE
    if name in ("list", "set", "dict", "tuple") and not node.args and not node.keywords:
        return _check_empty_ctor(name, node, ctx, expected)
    return None


def _check_len(node: ast.Call, ctx: CheckContext, check_expr: ExprCheckFn) -> TType:
    """Validate len(x) call."""
    if len(node.args) != 1 or node.keywords:
        ctx.expr_error(node, "TY204", "len() takes exactly 1 positional argument")
        return INT_TYPE
    arg_t = widen_literal(resolve_type(check_expr(node.args[0], ctx, None), ctx.type_env))
    if isinstance(arg_t, UnknownType):
        ctx.expr_error(node.args[0], "TY205", "Cannot call len() on 'unknown' without narrowing")
    elif arg_t == NONE_TYPE or (isinstance(arg_t, UnionType) and NONE_TYPE in arg_t.members):
        ctx.expr_error(node.args[0], "TY206", "Cannot call len() on possibly None value")
    elif (
        not isinstance(arg_t, (ListType, SetType, DictType, TupleType, TypedDictShape))
        and arg_t not in (STR_TYPE, BYTES_TYPE)
    ):
        ctx.expr_error(node.args[0], "TY204", f"Type {format_type(arg_t)!r} has no len()")
    return INT_TYPE


def _check_empty_ctor(
    name: str, node: ast.Call, ctx: CheckContext, expected: TType | None
) -> TType:
    """Check empty list(), set(), dict(), tuple() constructor calls."""
    exp = resolve_type(expected, ctx.type_env) if expected is not None else None
    if name == "list":
        if not isinstance(exp, ListType):
            ctx.expr_error(node, "TY201", "Empty list() requires a type annotation")
        return ListType(NEVER_TYPE)
    if name == "set":
        if not isinstance(exp, SetType):
            ctx.expr_error(node, "TY201", "Empty set() requires a type annotation")
        return SetType(NEVER_TYPE)
    if name == "dict":
        if not isinstance(exp, (DictType, TypedDictShape)):
            ctx.expr_error(node, "TY201", "Empty dict() requires a type annotation")
        return DictType(NEVER_TYPE, NEVER_TYPE)
    return TupleType(())


def _is_imported(expr: ast.expr, ctx: CheckContext) -> bool:
    """Return True if expr is a Name bound by an import statement."""
    if not isinstance(expr, ast.Name):
        return False
    sym = ctx.scope.lookup(expr.id)
    return sym is not None and sym.kind == "import"


def iter_elem_type(t: TType, ctx: CheckContext, node: ast.AST) -> TType:
    """Extract element type of an iterable or emit TY205/TY206/TY204."""
    res = widen_literal(resolve_type(t, ctx.type_env))
    if isinstance(res, UnknownType):
        ctx.expr_error(node, "TY205", "Cannot iterate over 'unknown' without narrowing")
        return UNKNOWN_TYPE
    if res == NONE_TYPE or (isinstance(res, UnionType) and NONE_TYPE in res.members):
        ctx.expr_error(node, "TY206", f"Cannot iterate over possibly None {format_type(res)!r}")
        return UNKNOWN_TYPE
    if isinstance(res, (ListType, SetType)):
        return res.elem
    if isinstance(res, DictType):
        return res.key
    if isinstance(res, TypedDictShape):
        return STR_TYPE
    if isinstance(res, TupleType):
        return make_union(*res.elems) if res.elems else NEVER_TYPE
    if res == STR_TYPE:
        return STR_TYPE
    if res == BYTES_TYPE:
        return INT_TYPE
    ctx.expr_error(node, "TY204", f"Type {format_type(res)!r} is not iterable")
    return UNKNOWN_TYPE


def check_dict_get(
    node: ast.Call, attr_node: ast.Attribute, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType | None:
    """Special-case dict.get() and TypedDictShape.get() for accurate optional return types."""
    recv = resolve_type(check_expr(attr_node.value, ctx, None), ctx.type_env)
    if isinstance(recv, NeverType):
        return NEVER_TYPE
    if isinstance(recv, UnknownType):
        ctx.expr_error(attr_node.value, "TY205", "Cannot access '.get' on 'unknown'")
        return NEVER_TYPE
    if recv == NONE_TYPE or (isinstance(recv, UnionType) and NONE_TYPE in recv.members):
        ctx.expr_error(attr_node.value, "TY206", "Cannot access '.get' on possibly None value")
        return NEVER_TYPE
    if not isinstance(recv, (DictType, TypedDictShape)):
        return None
    if not 1 <= len(node.args) <= 2 or node.keywords:
        ctx.expr_error(node, "TY204", "dict.get() expects 1 or 2 positional arguments")
        return NEVER_TYPE
    key_t = check_expr(node.args[0], ctx, None)
    def_t = check_expr(node.args[1], ctx, None) if len(node.args) == 2 else NONE_TYPE
    if isinstance(recv, DictType):
        if not is_assignable(key_t, recv.key, ctx.type_env):
            ctx.expr_error(node.args[0], "TY204", f"Invalid dict key type {format_type(key_t)!r}")
        return make_union(recv.value, def_t)
    if not (isinstance(node.args[0], ast.Constant) and isinstance(node.args[0].value, str)):
        ctx.expr_error(node.args[0], "TY207", "TypedDict .get() key must be a string literal")
        return NEVER_TYPE
    key_s = node.args[0].value
    field_map = {f.name: f for f in recv.fields}
    if key_s not in field_map:
        msg = f"Unknown key {key_s!r} on {recv.name or 'dict shape'}"
        ctx.expr_error(node.args[0], "TY207", msg)
        return NEVER_TYPE
    return make_union(field_map[key_s].type, def_t)
