"""AST type expression resolution helpers for .pyi stub loading."""

import ast

from tython._type_subst import substitute_type_vars
from tython.type_ops import make_union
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
    LiteralType,
    ParamType,
    SetType,
    TType,
    TupleType,
    TypeVarType,
)

_PRIMS: dict[str, TType] = {
    "int": INT_TYPE,
    "float": FLOAT_TYPE,
    "str": STR_TYPE,
    "bool": BOOL_TYPE,
    "bytes": BYTES_TYPE,
    "None": NONE_TYPE,
    "Any": UNKNOWN_TYPE,
    "object": UNKNOWN_TYPE,
    "Never": NEVER_TYPE,
    "NoReturn": NEVER_TYPE,
}
_WRAPPER_BASES = frozenset({"Annotated", "Final", "ClassVar", "Required", "NotRequired"})


def attr_chain(expr: ast.expr) -> str | None:
    """Flatten a Name or Attribute AST node into a dotted string."""
    if isinstance(expr, ast.Name):
        return expr.id
    if isinstance(expr, ast.Attribute):
        head = attr_chain(expr.value)
        return f"{head}.{expr.attr}" if head else None
    return None


def strip_typing_prefix(name: str) -> str:
    """Strip common typing module prefixes from a dotted name."""
    for prefix in ("typing.", "collections.abc.", "typing_extensions."):
        if name.startswith(prefix):
            return name[len(prefix) :]
    return name


def resolve_pyi_type(
    expr: ast.expr | None,
    type_env: dict[str, TType],
    type_params: frozenset[str],
    self_type: TType | None = None,
) -> TType:
    """Resolve a Python AST annotation expression from a .pyi file into a TType."""
    if expr is None:
        return UNKNOWN_TYPE
    if isinstance(expr, ast.Constant):
        if expr.value is None:
            return NONE_TYPE
        if isinstance(expr.value, str):
            try:
                parsed = ast.parse(expr.value, mode="eval").body
            except SyntaxError:
                return UNKNOWN_TYPE
            return resolve_pyi_type(parsed, type_env, type_params, self_type)
        return UNKNOWN_TYPE
    if isinstance(expr, ast.BinOp) and isinstance(expr.op, ast.BitOr):
        lt = resolve_pyi_type(expr.left, type_env, type_params, self_type)
        rt = resolve_pyi_type(expr.right, type_env, type_params, self_type)
        return make_union(lt, rt)
    if isinstance(expr, (ast.Name, ast.Attribute)):
        raw = attr_chain(expr) or ""
        name = strip_typing_prefix(raw)
        if name == "Self":
            return self_type if self_type is not None else UNKNOWN_TYPE
        if name in type_params:
            return TypeVarType(name)
        if name in _PRIMS:
            return _PRIMS[name]
        if name in type_env:
            return type_env[name]
        return UNKNOWN_TYPE
    if isinstance(expr, ast.Subscript):
        return _resolve_subscript(expr, type_env, type_params, self_type)
    return UNKNOWN_TYPE


def _resolve_subscript(
    expr: ast.Subscript,
    type_env: dict[str, TType],
    type_params: frozenset[str],
    self_type: TType | None,
) -> TType:
    """Resolve a generic or special-form subscript type expression in a .pyi stub."""
    base = strip_typing_prefix(attr_chain(expr.value) or "")
    elts = list(expr.slice.elts) if isinstance(expr.slice, ast.Tuple) else [expr.slice]
    if base in ("list", "List") and len(elts) == 1:
        return ListType(resolve_pyi_type(elts[0], type_env, type_params, self_type))
    if base in ("set", "Set") and len(elts) == 1:
        return SetType(resolve_pyi_type(elts[0], type_env, type_params, self_type))
    if base in ("dict", "Dict") and len(elts) == 2:
        k = resolve_pyi_type(elts[0], type_env, type_params, self_type)
        v = resolve_pyi_type(elts[1], type_env, type_params, self_type)
        return DictType(k, v)
    if base in ("tuple", "Tuple"):
        if len(elts) == 2 and isinstance(elts[1], ast.Constant) and elts[1].value is Ellipsis:
            return TupleType((resolve_pyi_type(elts[0], type_env, type_params, self_type),), True)
        if len(elts) == 1 and isinstance(elts[0], ast.Tuple) and not elts[0].elts:
            return TupleType(())
        return TupleType(
            tuple(resolve_pyi_type(e, type_env, type_params, self_type) for e in elts)
        )
    if base == "Union" and elts:
        return make_union(*(resolve_pyi_type(e, type_env, type_params, self_type) for e in elts))
    if base == "Optional" and len(elts) == 1:
        return make_union(resolve_pyi_type(elts[0], type_env, type_params, self_type), NONE_TYPE)
    if base == "Literal":
        lits = [v for e in elts if (v := _literal_val(e)) is not None]
        return make_union(*(LiteralType(v) for v in lits)) if lits else UNKNOWN_TYPE
    if base == "Callable" and len(elts) == 2:
        return _resolve_callable(elts[0], elts[1], type_env, type_params, self_type)
    if base in _WRAPPER_BASES and elts:
        return resolve_pyi_type(elts[0], type_env, type_params, self_type)
    if base in type_env:
        target = type_env[base]
        tp = target.type_params if isinstance(target, (ClassType, InterfaceType)) else ()
        if tp and len(tp) == len(elts):
            args = [resolve_pyi_type(e, type_env, type_params, self_type) for e in elts]
            return substitute_type_vars(target, dict(zip(tp, args, strict=True)))
        return target
    return UNKNOWN_TYPE


def _resolve_callable(
    params_node: ast.expr,
    ret_node: ast.expr,
    type_env: dict[str, TType],
    type_params: frozenset[str],
    self_type: TType | None,
) -> FuncType:
    """Resolve Callable[[Arg...], Ret] or Callable[..., Ret]."""
    if isinstance(params_node, ast.Constant) and params_node.value is Ellipsis:
        params: tuple[ParamType, ...] = (ParamType("*args", UNKNOWN_TYPE, has_default=True),)
    elif isinstance(params_node, ast.List):
        params = tuple(
            ParamType(f"p{i}", resolve_pyi_type(e, type_env, type_params, self_type))
            for i, e in enumerate(params_node.elts)
        )
    else:
        params = ()
    return FuncType(params, resolve_pyi_type(ret_node, type_env, type_params, self_type))


def _literal_val(expr: ast.expr) -> int | str | bool | None:
    """Extract int, str, or bool literal value from a Literal[...] element."""
    if isinstance(expr, ast.Constant) and isinstance(expr.value, (int, str, bool)):
        return expr.value
    if (
        isinstance(expr, ast.UnaryOp)
        and isinstance(expr.op, ast.USub)
        and isinstance(expr.operand, ast.Constant)
        and isinstance(expr.operand.value, int)
        and not isinstance(expr.operand.value, bool)
    ):
        return -expr.operand.value
    return None
