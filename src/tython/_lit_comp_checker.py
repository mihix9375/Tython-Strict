"""Container literal and comprehension checking for Tython."""

import ast
from collections.abc import Callable

from tython._builtin_calls import iter_elem_type
from tython._builtin_types import resolve_type_expr
from tython._check_ctx import CheckContext
from tython._union_lit import check_dict_against_union
from tython.binder import Scope, Symbol
from tython.narrowing import combine_facts, extract_narrowing
from tython.subtyping import is_assignable, narrow_none, resolve_type
from tython.type_ops import format_type, make_union
from tython.typesys import (
    NEVER_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    DictType,
    FieldSpec,
    ListType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    UnionType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


def check_seq(
    node: ast.List | ast.Set | ast.Tuple,
    ctx: CheckContext,
    exp: TType | None,
    check_expr: ExprCheckFn,
) -> TType:
    """Check list, set, and tuple literal expressions."""
    res_exp = narrow_none(resolve_type(exp, ctx.type_env), False) if exp is not None else None
    if isinstance(node, ast.Tuple):
        if (
            isinstance(res_exp, TupleType)
            and not res_exp.variadic
            and len(res_exp.elems) == len(node.elts)
        ):
            elems = tuple(
                check_expr(e, ctx, et) for e, et in zip(node.elts, res_exp.elems, strict=True)
            )
            return TupleType(elems)
        el_exp = (
            res_exp.elems[0]
            if isinstance(res_exp, TupleType) and res_exp.variadic and res_exp.elems
            else None
        )
        return TupleType(tuple(check_expr(e, ctx, el_exp) for e in node.elts))
    is_list = isinstance(node, ast.List)
    if not node.elts:
        if (is_list and not isinstance(res_exp, ListType)) or (
            not is_list and not isinstance(res_exp, SetType)
        ):
            kind = "list" if is_list else "set"
            ctx.expr_error(node, "TY201", f"Empty {kind} literal requires a type annotation")
        return ListType(NEVER_TYPE) if is_list else SetType(NEVER_TYPE)
    elem_exp = (
        res_exp.elem
        if (is_list and isinstance(res_exp, ListType))
        or (not is_list and isinstance(res_exp, SetType))
        else None
    )
    elt_types = [check_expr(e, ctx, elem_exp) for e in node.elts]
    if elem_exp is not None and all(is_assignable(et, elem_exp, ctx.type_env) for et in elt_types):
        return ListType(elem_exp) if is_list else SetType(elem_exp)
    u = make_union(*elt_types)
    return ListType(u) if is_list else SetType(u)


def check_dict_lit(
    node: ast.Dict, ctx: CheckContext, exp: TType | None, check_expr: ExprCheckFn
) -> TType:
    """Check dict literals against DictType, TypedDictShape, or infer structural shape."""
    res_exp = narrow_none(resolve_type(exp, ctx.type_env), False) if exp is not None else None
    if isinstance(res_exp, TypedDictShape):
        return _check_typed_dict_lit(node, res_exp, ctx, check_expr)
    if isinstance(res_exp, DictType):
        return _check_homogeneous_dict_lit(node, res_exp, ctx, check_expr)
    if isinstance(res_exp, UnionType):
        matched = check_dict_against_union(
            node, res_exp, ctx, check_expr, _check_typed_dict_lit, _check_homogeneous_dict_lit
        )
        if matched is not None:
            return matched
    if not node.keys:
        ctx.expr_error(node, "TY201", "Empty dict literal requires a type annotation")
        return DictType(NEVER_TYPE, NEVER_TYPE)
    if all(isinstance(k, ast.Constant) and isinstance(k.value, str) for k in node.keys):
        fields: list[FieldSpec] = []
        for k, v in zip(node.keys, node.values, strict=True):
            assert isinstance(k, ast.Constant) and isinstance(k.value, str)
            ctx.expr_types[id(k)] = STR_TYPE
            fields.append(FieldSpec(k.value, check_expr(v, ctx, None), True))
        return TypedDictShape(None, tuple(fields))
    kts = [check_expr(k, ctx, None) for k in node.keys if k is not None]
    vts = [check_expr(v, ctx, None) for v in node.values]
    return DictType(make_union(*kts), make_union(*vts))


def _check_homogeneous_dict_lit(
    node: ast.Dict, res_exp: DictType, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Validate a dict literal against a homogeneous DictType."""
    kt = [check_expr(k, ctx, res_exp.key) for k in node.keys if k is not None]
    vt = [check_expr(v, ctx, res_exp.value) for v in node.values]
    if not node.keys:
        return DictType(NEVER_TYPE, NEVER_TYPE)
    if all(is_assignable(k, res_exp.key, ctx.type_env) for k in kt) and all(
        is_assignable(v, res_exp.value, ctx.type_env) for v in vt
    ):
        return res_exp
    return DictType(make_union(*kt), make_union(*vt))


def _check_typed_dict_lit(
    node: ast.Dict, shape: TypedDictShape, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Validate a direct dict literal against a TypedDictShape (including TY209)."""
    f_map = {f.name: f for f in shape.fields}
    seen: set[str] = set()
    for k, v in zip(node.keys, node.values, strict=True):
        if not (isinstance(k, ast.Constant) and isinstance(k.value, str)):
            if k is not None:
                check_expr(k, ctx, None)
            check_expr(v, ctx, None)
            ctx.expr_error(node, "TY204", "TypedDict keys must be string literals")
            continue
        ctx.expr_types[id(k)] = STR_TYPE
        key = k.value
        seen.add(key)
        if key not in f_map:
            check_expr(v, ctx, None)
            msg = f"Excess property {key!r} not in {shape.name or 'dict shape'}"
            ctx.expr_error(k, "TY209", msg)
            continue
        vt = check_expr(v, ctx, f_map[key].type)
        if not is_assignable(vt, f_map[key].type, ctx.type_env):
            msg = f"Field {key!r} expects {format_type(f_map[key].type)!r}, got {format_type(vt)!r}"
            ctx.expr_error(v, "TY204", msg)
    for f in shape.fields:
        if f.required and f.name not in seen:
            ctx.expr_error(node, "TY204", f"Missing required key {f.name!r}")
    return shape


def bind_comp_gens(
    gens: list[ast.comprehension], ctx: CheckContext, check_expr: ExprCheckFn
) -> CheckContext:
    """Bind comprehension targets and apply comprehension filter narrowings."""
    cur = ctx.with_scope(Scope(ctx.scope))
    for gen in gens:
        elem_t = iter_elem_type(check_expr(gen.iter, cur, None), cur, gen.iter)
        _bind_comp_target(gen.target, elem_t, cur.scope)
        for cond in gen.ifs:
            check_expr(cond, cur, None)
            t_f, _ = extract_narrowing(
                cond, cur.lookup_var, lambda e, c=cur: resolve_type_expr(e, c), cur.type_env
            )
            cur = cur.with_facts(combine_facts(cur.facts, t_f))
    return cur


def _bind_comp_target(target: ast.expr, elem_t: TType, scope: Scope) -> None:
    """Bind comprehension loop variable(s) into comprehension scope."""
    line, col = getattr(target, "lineno", 1), getattr(target, "col_offset", 0) + 1
    if isinstance(target, ast.Name):
        scope.symbols[target.id] = Symbol(target.id, elem_t, "let", line, col)
    elif isinstance(target, (ast.Tuple, ast.List)):
        if isinstance(elem_t, TupleType) and len(elem_t.elems) == len(target.elts):
            for sub, st in zip(target.elts, elem_t.elems, strict=True):
                _bind_comp_target(sub, st, scope)
        else:
            for sub in target.elts:
                _bind_comp_target(sub, UNKNOWN_TYPE, scope)


def check_comp(
    node: ast.ListComp | ast.SetComp | ast.GeneratorExp,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
) -> TType:
    """Check list/set/generator comprehension expressions."""
    cur = bind_comp_gens(node.generators, ctx, check_expr)
    elt_t = check_expr(node.elt, cur, None)
    return SetType(elt_t) if isinstance(node, ast.SetComp) else ListType(elt_t)


def check_dict_comp(
    node: ast.DictComp, ctx: CheckContext, check_expr: ExprCheckFn
) -> TType:
    """Check dictionary comprehension expressions."""
    cur = bind_comp_gens(node.generators, ctx, check_expr)
    return DictType(check_expr(node.key, cur, None), check_expr(node.value, cur, None))
