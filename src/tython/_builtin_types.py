"""Built-in functions, exception types, and attribute resolution for Tython."""

import ast

from tython._check_ctx import CheckContext
from tython._container_methods import container_method
from tython._ops_checker import widen_literal
from tython._type_subst import collect_class_members, find_private_owner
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
    UNKNOWN_TYPE,
    ClassType,
    DictType,
    FuncType,
    InterfaceType,
    ListType,
    ModuleType,
    ParamType,
    SetType,
    TType,
    TupleType,
    UnionType,
)

FORBIDDEN_CALLS: frozenset[str] = frozenset({
    "eval", "exec", "compile", "setattr", "delattr",
    "globals", "locals", "__import__", "getattr",
})

BUILTIN_DECORATORS: frozenset[str] = frozenset({
    "boundary", "dataclass", "staticmethod", "classmethod", "property",
})

EXCEPTION_NAMES: frozenset[str] = frozenset({
    "BaseException", "Exception", "ValueError", "TypeError", "KeyError",
    "IndexError", "RuntimeError", "LookupError", "AttributeError",
    "OSError", "FileNotFoundError", "ZeroDivisionError",
    "AssertionError", "NotImplementedError",
})

_EXC_INIT = FuncType(
    (ParamType("self", UNKNOWN_TYPE), ParamType("*args", UNKNOWN_TYPE, True)),
    NONE_TYPE,
)

_BUILTIN_FUNCS: dict[str, TType] = {
    "True": BOOL_TYPE,
    "False": BOOL_TYPE,
    "None": NONE_TYPE,
    "abs": FuncType((ParamType("x", FLOAT_TYPE),), FLOAT_TYPE),
    "round": FuncType((ParamType("n", FLOAT_TYPE), ParamType("d", INT_TYPE, True)), FLOAT_TYPE),
    "ord": FuncType((ParamType("c", STR_TYPE),), INT_TYPE),
    "chr": FuncType((ParamType("i", INT_TYPE),), STR_TYPE),
    "id": FuncType((ParamType("obj", UNKNOWN_TYPE),), INT_TYPE),
    "hash": FuncType((ParamType("obj", UNKNOWN_TYPE),), INT_TYPE),
    "repr": FuncType((ParamType("obj", UNKNOWN_TYPE),), STR_TYPE),
    "print": FuncType((ParamType("*args", UNKNOWN_TYPE, True),), NONE_TYPE),
    "input": FuncType((ParamType("prompt", STR_TYPE, True),), STR_TYPE),
    "int": FuncType((ParamType("x", UNKNOWN_TYPE, True),), INT_TYPE),
    "float": FuncType((ParamType("x", UNKNOWN_TYPE, True),), FLOAT_TYPE),
    "str": FuncType((ParamType("x", UNKNOWN_TYPE, True),), STR_TYPE),
    "bool": FuncType((ParamType("x", UNKNOWN_TYPE, True),), BOOL_TYPE),
    "bytes": FuncType((ParamType("x", UNKNOWN_TYPE, True),), BYTES_TYPE),
    "issubclass": FuncType(
        (ParamType("cls", UNKNOWN_TYPE), ParamType("info", UNKNOWN_TYPE)), BOOL_TYPE
    ),
}


def lookup_builtin_value(name: str) -> TType | None:
    """Return the static type of a built-in value, function, or exception class."""
    if name in _BUILTIN_FUNCS:
        return _BUILTIN_FUNCS[name]
    if name in EXCEPTION_NAMES:
        bases = ("Exception",) if name != "Exception" else ()
        return ClassType(name, (), (("__init__", _EXC_INIT),), bases)
    return None


def resolve_type_expr(expr: ast.expr, ctx: CheckContext) -> TType | None:
    """Resolve a runtime type expression (used in isinstance) into a TType."""
    if isinstance(expr, ast.Constant) and expr.value is None:
        return NONE_TYPE
    if isinstance(expr, ast.Tuple):
        parts = [resolve_type_expr(e, ctx) for e in expr.elts]
        if any(p is None for p in parts):
            return None
        return make_union(*(p for p in parts if p is not None))
    if isinstance(expr, ast.BinOp) and isinstance(expr.op, ast.BitOr):
        lt = resolve_type_expr(expr.left, ctx)
        rt = resolve_type_expr(expr.right, ctx)
        return make_union(lt, rt) if lt is not None and rt is not None else None
    if isinstance(expr, ast.Name):
        prim: dict[str, TType] = {
            "int": INT_TYPE, "float": FLOAT_TYPE, "str": STR_TYPE,
            "bool": BOOL_TYPE, "bytes": BYTES_TYPE,
            "list": ListType(UNKNOWN_TYPE), "set": SetType(UNKNOWN_TYPE),
            "dict": DictType(UNKNOWN_TYPE, UNKNOWN_TYPE),
            "tuple": TupleType((UNKNOWN_TYPE,), variadic=True),
        }
        if expr.id in prim:
            return prim[expr.id]
        if expr.id in ctx.type_env:
            return resolve_type(ctx.type_env[expr.id], ctx.type_env)
        if expr.id in EXCEPTION_NAMES:
            return lookup_builtin_value(expr.id)
    return None


def strip_self(fn: FuncType) -> FuncType:
    """Strip leading 'self' or 'cls' parameter from a bound method signature."""
    if fn.params and fn.params[0].name in ("self", "cls"):
        return FuncType(fn.params[1:], fn.ret, fn.type_params)
    return fn


def resolve_attribute(obj_t: TType, attr: str, ctx: CheckContext, node: ast.AST) -> TType:
    """Resolve attribute or method access on a non-None, non-unknown TType."""
    res = resolve_type(obj_t, ctx.type_env)
    if isinstance(res, UnionType):
        return make_union(*(resolve_attribute(m, attr, ctx, node) for m in res.members))
    if isinstance(res, ModuleType):
        if attr in res.private_names:
            ctx.expr_error(node, "TY211", f"Symbol {attr!r} is private to module {res.name!r}")
            return NEVER_TYPE
        members = dict(res.members)
        if attr in members:
            return members[attr]
        ctx.expr_error(node, "TY204", f"Module {res.name!r} has no exported member {attr!r}")
        return NEVER_TYPE
    if isinstance(res, (ClassType, InterfaceType)):
        if isinstance(res, ClassType):
            owner = find_private_owner(res, attr, ctx.type_env)
            if owner is not None and ctx.in_class != owner:
                ctx.expr_error(
                    node, "TY211", f"Member {attr!r} is private to class {owner!r}"
                )
                return NEVER_TYPE
        attrs, methods = collect_class_members(res, ctx.type_env)
        if attr in attrs:
            f = attrs[attr]
            return f.type if f.required else make_union(f.type, NONE_TYPE)
        if attr in methods:
            return strip_self(methods[attr])
        ctx.expr_error(node, "TY204", f"Type {res.name!r} has no attribute {attr!r}")
        return UNKNOWN_TYPE
    method = container_method(widen_literal(res), attr)
    if method is not None:
        return method
    ctx.expr_error(node, "TY204", f"Type {format_type(res)!r} has no attribute {attr!r}")
    return UNKNOWN_TYPE
