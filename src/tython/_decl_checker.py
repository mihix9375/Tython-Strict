"""Declaration checking (FuncDef, ClassDef, InterfaceDef) for Tython."""

import ast
from collections.abc import Callable

from tython._builtin_types import BUILTIN_DECORATORS, lookup_builtin_value
from tython._check_ctx import CheckContext
from tython._expr_checker import check_expr
from tython.binder import Scope, Symbol, resolve_func_type, resolve_type_node
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.narrowing import block_terminates
from tython.nodes import Stmt, VarDeclStmt
from tython.subtyping import is_assignable, resolve_type
from tython.type_ops import format_type
from tython.typesys import (
    NONE_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    NeverType,
    ParamType,
    TypeRef,
    TypeVarType,
)

BlockCheckFn = Callable[[tuple[Stmt, ...], CheckContext], CheckContext]


def check_interface_def(stmt: InterfaceDef, ctx: CheckContext) -> None:
    """Validate parameter and return annotations on InterfaceDef methods (TY201)."""
    for m in stmt.methods:
        for idx, p in enumerate(m.params):
            if idx == 0 and p.name in ("self", "cls"):
                continue
            if p.type_ann is None:
                msg = f"Parameter {p.name!r} of method {m.name!r} requires a type annotation"
                ctx.error(p.line, p.col, "TY201", msg)
        if m.ret is None and m.name != "__init__":
            ctx.error(m.line, m.col, "TY201", f"Method {m.name!r} requires a return annotation")


def check_func_def(
    fn: FuncDef,
    ctx: CheckContext,
    check_block: BlockCheckFn,
    in_class: str | None = None,
    class_tp: tuple[str, ...] = (),
) -> None:
    """Check a FuncDef signature (TY201), body, and missing returns (TY208)."""
    _check_decorators(fn.decorators, ctx)
    self_t = TypeRef(in_class) if in_class is not None else None
    fn_type = resolve_func_type(
        fn, ctx.type_env, [], ctx.filename, self_type=self_t, extra_type_params=frozenset(class_tp)
    )
    for idx, p in enumerate(fn.params):
        if idx == 0 and in_class is not None and p.name in ("self", "cls"):
            continue
        if p.type_ann is None:
            ctx.error(p.line, p.col, "TY201", f"Parameter {p.name!r} requires a type annotation")
        if p.default is not None:
            pt = fn_type.params[idx].type
            dt = check_expr(p.default, ctx, pt)
            if not is_assignable(dt, pt, ctx.type_env):
                msg = f"Default value {format_type(dt)!r} incompatible with {format_type(pt)!r}"
                ctx.expr_error(p.default, "TY204", msg)

    is_init = in_class is not None and fn.name == "__init__"
    if fn.ret is None and not is_init:
        ctx.error(fn.line, fn.col, "TY201", f"Function {fn.name!r} requires a return annotation")

    fn_scope = Scope(ctx.scope)
    local_env = dict(ctx.type_env)
    for tp_name in (*class_tp, *fn.type_params):
        local_env[tp_name] = TypeVarType(tp_name)

    for p_node, p_type in zip(fn.params, fn_type.params, strict=True):
        if not fn_scope.define(Symbol(p_node.name, p_type.type, "param", p_node.line, p_node.col)):
            ctx.error(p_node.line, p_node.col, "TY101", f"Duplicate parameter {p_node.name!r}")

    ret_t = NONE_TYPE if (fn.ret is None and is_init) else (
        fn_type.ret if fn.ret is not None else UNKNOWN_TYPE
    )
    body_ctx = ctx.with_func(fn_scope, ret_t, in_class)
    body_ctx.type_env = local_env
    check_block(fn.body, body_ctx)

    if fn.ret is not None:
        res_ret = resolve_type(ret_t, local_env)
        if (
            res_ret != NONE_TYPE
            and not isinstance(res_ret, NeverType)
            and not block_terminates(fn.body, body_ctx.exhausted_matches)
        ):
            msg = f"Function {fn.name!r} does not return on all paths"
            ctx.error(fn.line, fn.col, "TY208", msg)


def check_class_def(cls: ClassDef, ctx: CheckContext, check_block: BlockCheckFn) -> None:
    """Check a ClassDef's decorators, field defaults, dataclass constructor, and methods."""
    _check_decorators(cls.decorators, ctx)
    has_dc = any(_is_named_dec(d, "dataclass") for d in cls.decorators)
    has_init = any(m.name == "__init__" for m in cls.methods)
    cls_t = ctx.type_env.get(cls.name)
    if has_dc and not has_init and isinstance(cls_t, ClassType):
        ctx.dataclass_params[cls.name] = tuple(
            ParamType(a.name, a.type, has_default=not a.required) for a in cls_t.attrs
        )

    tp = frozenset(cls.type_params)
    for stmt in cls.body:
        if isinstance(stmt, FuncDef):
            check_func_def(stmt, ctx, check_block, in_class=cls.name, class_tp=cls.type_params)
        elif isinstance(stmt, VarDeclStmt) and stmt.value is not None and stmt.type_ann is not None:
            ann_t = resolve_type_node(stmt.type_ann, ctx.type_env, [], ctx.filename, tp)
            vt = check_expr(stmt.value, ctx, ann_t)
            if not is_assignable(vt, ann_t, ctx.type_env):
                ctx.expr_error(
                    stmt.value, "TY204",
                    f"Field {stmt.name!r} expects {format_type(ann_t)!r}, got {format_type(vt)!r}",
                )


def _is_named_dec(dec: ast.expr, name: str) -> bool:
    """Return True if decorator expression is Name(name) or Call(Name(name), ...)."""
    if isinstance(dec, ast.Name):
        return dec.id == name
    return isinstance(dec, ast.Call) and isinstance(dec.func, ast.Name) and dec.func.id == name


def _check_decorators(decorators: tuple[ast.expr, ...], ctx: CheckContext) -> None:
    """Validate decorator expressions while recognizing built-in Tython decorators."""
    for dec in decorators:
        if isinstance(dec, ast.Name) and dec.id in BUILTIN_DECORATORS:
            continue
        if (
            isinstance(dec, ast.Call)
            and isinstance(dec.func, ast.Name)
            and dec.func.id in BUILTIN_DECORATORS
        ):
            for a in dec.args:
                check_expr(a, ctx, None)
            for kw in dec.keywords:
                check_expr(kw.value, ctx, None)
            continue
        if isinstance(dec, ast.Name) and (ctx.lookup_var(dec.id) or lookup_builtin_value(dec.id)):
            continue
        check_expr(dec, ctx, None)
