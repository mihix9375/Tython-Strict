"""Union-targeted dictionary literal checking helpers for Tython."""

import ast
from collections.abc import Callable

from tython._check_ctx import CheckContext
from tython.subtyping import resolve_type
from tython.typesys import DictType, TType, TypedDictShape, UnionType

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]
ShapeCheckFn = Callable[[ast.Dict, TypedDictShape, CheckContext, ExprCheckFn], TType]
DictCheckFn = Callable[[ast.Dict, DictType, CheckContext, ExprCheckFn], TType]


def _probe_context(ctx: CheckContext) -> CheckContext:
    """Create an isolated CheckContext sharing env/scope but with empty diagnostics."""
    return CheckContext(
        filename=ctx.filename,
        scope=ctx.scope,
        type_env=ctx.type_env,
        diagnostics=[],
        expr_types={},
        var_types={},
        facts=ctx.facts,
        ret_type=ctx.ret_type,
        in_class=ctx.in_class,
        dataclass_params=ctx.dataclass_params,
        loader=ctx.loader,
    )


def _iter_union_members(t: TType, env: dict[str, TType]) -> list[TType]:
    """Flatten resolved members of a UnionType."""
    out: list[TType] = []
    res = resolve_type(t, env)
    if isinstance(res, UnionType):
        for m in res.members:
            out.extend(_iter_union_members(m, env))
    else:
        out.append(res)
    return out


def check_dict_against_union(
    node: ast.Dict,
    union_t: UnionType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    check_shape: ShapeCheckFn,
    check_dict: DictCheckFn,
) -> TType | None:
    """Try checking a dict literal against TypedDictShape/DictType members of a union."""
    members = _iter_union_members(union_t, ctx.type_env)
    shapes = [m for m in members if isinstance(m, TypedDictShape)]
    dicts = [m for m in members if isinstance(m, DictType)]
    if not shapes and not dicts:
        return None

    for shape in shapes:
        probe = _probe_context(ctx)
        res = check_shape(node, shape, probe, check_expr)
        if not probe.diagnostics:
            ctx.expr_types.update(probe.expr_types)
            return res

    for d_type in dicts:
        probe = _probe_context(ctx)
        res = check_dict(node, d_type, probe, check_expr)
        if not probe.diagnostics:
            ctx.expr_types.update(probe.expr_types)
            return res

    return None
