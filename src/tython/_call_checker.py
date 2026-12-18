"""Call, constructor, and generic function invocation checking for Tython."""

import ast
from collections.abc import Callable

from tython._builtin_calls import check_dict_get, check_special_builtin
from tython._builtin_types import FORBIDDEN_CALLS, strip_self
from tython._check_ctx import CheckContext
from tython._type_subst import collect_class_members, substitute_type_vars
from tython.subtyping import is_assignable, resolve_type
from tython.type_ops import format_type
from tython.typesys import (
    NEVER_TYPE,
    NONE_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    DictType,
    FuncType,
    ListType,
    NeverType,
    SetType,
    TType,
    TupleType,
    TypeVarType,
    UnionType,
    UnknownType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def check_call_expr(
    node: ast.Call,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    expected: TType | None,
) -> TType:
    """Type-check a function, method, builtin, or class constructor call."""
    if isinstance(node.func, ast.Name):
        name = node.func.id
        if name in FORBIDDEN_CALLS:
            ctx.expr_error(node, "TY301", f"Forbidden dynamic call {name!r}")
            return NEVER_TYPE
        special = check_special_builtin(name, node, ctx, check_expr, expected)
        if special is not None:
            return special
    if isinstance(node.func, ast.Attribute) and node.func.attr == "get":
        got = check_dict_get(node, node.func, ctx, check_expr)
        if got is not None:
            return got

    callee_t = resolve_type(check_expr(node.func, ctx, None), ctx.type_env)
    if isinstance(callee_t, NeverType):
        return NEVER_TYPE
    if isinstance(callee_t, UnknownType):
        ctx.expr_error(node, "TY205", "Cannot call value of type 'unknown' without narrowing")
        return NEVER_TYPE
    if callee_t == NONE_TYPE or (
        isinstance(callee_t, UnionType) and any(m == NONE_TYPE for m in callee_t.members)
    ):
        msg = f"Cannot call possibly None value of type {format_type(callee_t)!r}"
        ctx.expr_error(node, "TY206", msg)
        return NEVER_TYPE
    if isinstance(callee_t, ClassType):
        return _check_class_call(callee_t, node, ctx, check_expr)
    if isinstance(callee_t, FuncType):
        return _check_func_args(callee_t, node, ctx, check_expr)
    ctx.expr_error(node, "TY204", f"Type {format_type(callee_t)!r} is not callable")
    return UNKNOWN_TYPE


def _check_class_call(
    cls: ClassType, node: ast.Call, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Check constructor call on a ClassType."""
    if "__init__" in cls.private_methods and ctx.in_class != cls.name:
        ctx.expr_error(node, "TY211", f"Member '__init__' is private to class {cls.name!r}")
    _, methods = collect_class_members(cls, ctx.type_env)
    if "__init__" in methods:
        init_fn = strip_self(methods["__init__"])
        init_fn = FuncType(init_fn.params, cls, cls.type_params)
        return _check_func_args(init_fn, node, ctx, check_expr)
    if cls.name in ctx.dataclass_params:
        dc_fn = FuncType(ctx.dataclass_params[cls.name], cls, cls.type_params)
        return _check_func_args(dc_fn, node, ctx, check_expr)
    if node.args or node.keywords:
        ctx.expr_error(node, "TY204", f"{cls.name}() takes no arguments")
    return cls


def _check_func_args(
    fn: FuncType, node: ast.Call, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Check positional and keyword arguments against a FuncType signature."""
    if len(fn.params) == 1 and fn.params[0].name.startswith("*"):
        for a in node.args:
            check_expr(a, ctx, None)
        for kw in node.keywords:
            check_expr(kw.value, ctx, None)
        return fn.ret

    mapping: dict[str, TType] = {}
    has_tv = bool(fn.type_params)
    if len(node.args) > len(fn.params):
        msg = f"Expected at most {len(fn.params)} args, got {len(node.args)}"
        ctx.expr_error(node, "TY204", msg)

    bound: set[int] = set()
    for idx, arg in enumerate(node.args):
        if idx >= len(fn.params):
            check_expr(arg, ctx, None)
            continue
        bound.add(idx)
        _check_single_arg(arg, fn.params[idx].type, ctx, check_expr, mapping, has_tv)

    name_to_idx = {p.name: i for i, p in enumerate(fn.params)}
    for kw in node.keywords:
        if kw.arg is None or kw.arg not in name_to_idx:
            check_expr(kw.value, ctx, None)
            ctx.expr_error(kw, "TY204", f"Unexpected keyword argument {kw.arg!r}")
            continue
        idx = name_to_idx[kw.arg]
        if idx in bound:
            ctx.expr_error(kw, "TY204", f"Multiple values for argument {kw.arg!r}")
        bound.add(idx)
        _check_single_arg(kw.value, fn.params[idx].type, ctx, check_expr, mapping, has_tv)

    for idx, p in enumerate(fn.params):
        if idx not in bound and not p.has_default and not p.name.startswith("*"):
            ctx.expr_error(node, "TY204", f"Missing required argument {p.name!r}")

    return substitute_type_vars(fn.ret, mapping) if mapping else fn.ret


def _check_single_arg(
    arg: ast.expr,
    param_t: TType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    mapping: dict[str, TType],
    infer_tv: bool,
) -> None:
    """Check one call argument against param_t, unifying type variables if generic."""
    exp = substitute_type_vars(param_t, mapping) if mapping else param_t
    arg_t = check_expr(arg, ctx, exp)
    if infer_tv:
        _unify_tv(param_t, arg_t, mapping, ctx.type_env)
        exp = substitute_type_vars(param_t, mapping)
    if not is_assignable(arg_t, exp, ctx.type_env):
        ctx.expr_error(
            arg, "TY204",
            f"Argument type {format_type(arg_t)!r} incompatible with {format_type(exp)!r}",
        )


def _unify_tv(pat: TType, arg: TType, mapping: dict[str, TType], env: dict[str, TType]) -> None:
    """Infer TypeVarType bindings by structural matching between pat and arg."""
    if isinstance(pat, TypeVarType):
        if (
            pat.name not in mapping
            or isinstance(mapping[pat.name], NeverType)
            or is_assignable(mapping[pat.name], arg, env)
        ):
            mapping[pat.name] = arg
        return
    if (
        (isinstance(pat, ListType) and isinstance(arg, ListType))
        or (isinstance(pat, SetType) and isinstance(arg, SetType))
    ):
        _unify_tv(pat.elem, arg.elem, mapping, env)
    elif isinstance(pat, DictType) and isinstance(arg, DictType):
        _unify_tv(pat.key, arg.key, mapping, env)
        _unify_tv(pat.value, arg.value, mapping, env)
    elif (
        isinstance(pat, TupleType)
        and isinstance(arg, TupleType)
        and len(pat.elems) == len(arg.elems)
    ):
        for pe, ae in zip(pat.elems, arg.elems, strict=True):
            _unify_tv(pe, ae, mapping, env)
