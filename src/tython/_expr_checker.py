"""Expression type inference and checking for Tython."""

import ast

from tython._builtin_types import (
    FORBIDDEN_CALLS,
    lookup_builtin_value,
    resolve_attribute,
    resolve_type_expr,
)
from tython._call_checker import check_call_expr
from tython._check_ctx import CheckContext
from tython._lit_comp_checker import check_comp, check_dict_comp, check_dict_lit, check_seq
from tython._ops_checker import check_bin_op, check_compare, check_unary_op
from tython._subscript_checker import check_subscript
from tython.narrowing import combine_facts, extract_narrowing
from tython.subtyping import narrow_none, resolve_type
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
    LiteralType,
    NeverType,
    TType,
    UnionType,
    UnknownType,
)


def check_expr(node: ast.expr, ctx: CheckContext, expected: TType | None = None) -> TType:
    """Infer and validate the static type of an ast.expr, recording it in ctx.expr_types."""
    res = _infer_expr(node, ctx, expected)
    ctx.expr_types[id(node)] = res
    return res


def _expects_literal(expected: TType | None, env: dict[str, TType]) -> bool:
    """Return True if expected is or contains a LiteralType."""
    if expected is None:
        return False
    res = resolve_type(expected, env)
    if isinstance(res, LiteralType):
        return True
    if isinstance(res, UnionType):
        return any(isinstance(resolve_type(m, env), LiteralType) for m in res.members)
    return False


def _infer_expr(node: ast.expr, ctx: CheckContext, expected: TType | None) -> TType:
    """Dispatch expression type checking by AST node type."""
    if isinstance(node, ast.Constant):
        return _check_constant(node.value, expected, ctx.type_env)
    if isinstance(node, ast.Name):
        return _check_name(node, ctx)
    if isinstance(node, ast.JoinedStr):
        for val in node.values:
            check_expr(val, ctx, None)
        return STR_TYPE
    if isinstance(node, ast.FormattedValue):
        check_expr(node.value, ctx, None)
        if node.format_spec is not None:
            check_expr(node.format_spec, ctx, None)
        return STR_TYPE
    if isinstance(node, ast.UnaryOp):
        if (
            isinstance(node.op, ast.USub)
            and isinstance(node.operand, ast.Constant)
            and isinstance(node.operand.value, int)
            and not isinstance(node.operand.value, bool)
            and _expects_literal(expected, ctx.type_env)
        ):
            ctx.expr_types[id(node.operand)] = LiteralType(node.operand.value)
            return LiteralType(-node.operand.value)
        return check_unary_op(node, ctx, check_expr)
    if isinstance(node, ast.BinOp):
        lt = check_expr(node.left, ctx, None)
        rt = check_expr(node.right, ctx, None)
        return check_bin_op(node.op, lt, rt, node, ctx)
    if isinstance(node, ast.BoolOp):
        return _check_boolop(node, ctx)
    if isinstance(node, ast.Compare):
        return check_compare(node, ctx, check_expr)
    if isinstance(node, (ast.List, ast.Set, ast.Tuple)):
        return check_seq(node, ctx, expected, check_expr)
    if isinstance(node, ast.Dict):
        return check_dict_lit(node, ctx, expected, check_expr)
    if isinstance(node, (ast.ListComp, ast.SetComp, ast.GeneratorExp)):
        return check_comp(node, ctx, check_expr)
    if isinstance(node, ast.DictComp):
        return check_dict_comp(node, ctx, check_expr)
    if isinstance(node, ast.Subscript):
        return check_subscript(node, ctx, check_expr)
    if isinstance(node, ast.Attribute):
        return _check_attr(node, ctx)
    if isinstance(node, ast.Call):
        return check_call_expr(node, ctx, check_expr, expected)
    if isinstance(node, ast.IfExp):
        return _check_ifexp(node, ctx, expected)
    ctx.expr_error(node, "TY204", f"Unsupported expression {type(node).__name__}")
    return UNKNOWN_TYPE


def _check_constant(val: object, expected: TType | None, env: dict[str, TType]) -> TType:
    """Map Python literal constant to strict Tython type."""
    if val is None:
        return NONE_TYPE
    if isinstance(val, bool):
        return LiteralType(val) if _expects_literal(expected, env) else BOOL_TYPE
    if isinstance(val, int):
        return LiteralType(val) if _expects_literal(expected, env) else INT_TYPE
    if isinstance(val, float):
        return FLOAT_TYPE
    if isinstance(val, str):
        return LiteralType(val) if _expects_literal(expected, env) else STR_TYPE
    if isinstance(val, bytes):
        return BYTES_TYPE
    return UNKNOWN_TYPE


def _check_name(node: ast.Name, ctx: CheckContext) -> TType:
    """Look up a Name in forbidden builtins, local/enclosing scopes, and safe builtins."""
    if node.id in FORBIDDEN_CALLS:
        ctx.expr_error(node, "TY301", f"Forbidden dynamic reference {node.id!r}")
        return NEVER_TYPE
    found = ctx.lookup_var(node.id)
    if found is not None:
        return found
    builtin = lookup_builtin_value(node.id)
    if builtin is not None:
        return builtin
    ctx.expr_error(node, "TY202", f"Undeclared identifier {node.id!r}")
    return NEVER_TYPE


def _check_boolop(node: ast.BoolOp, ctx: CheckContext) -> TType:
    """Check 'and'/'or' with sequential narrowing and accurate union return type."""
    cur = ctx
    is_and = isinstance(node.op, ast.And)
    val_types: list[TType] = []
    for idx, val in enumerate(node.values):
        vt = check_expr(val, cur, None)
        val_types.append(vt)
        if idx < len(node.values) - 1:
            t_f, e_f = extract_narrowing(
                val, cur.lookup_var, lambda e, c=cur: resolve_type_expr(e, c), ctx.type_env
            )
            cur = cur.with_facts(combine_facts(cur.facts, t_f if is_and else e_f))
    if not is_and and len(val_types) > 1:
        narrowed = [narrow_none(resolve_type(v, ctx.type_env), False) for v in val_types[:-1]]
        return make_union(*narrowed, val_types[-1])
    return make_union(*val_types)


def _check_attr(node: ast.Attribute, ctx: CheckContext) -> TType:
    """Check attribute access, enforcing unknown isolation and strict None checks."""
    obj_t = resolve_type(check_expr(node.value, ctx, None), ctx.type_env)
    if isinstance(obj_t, NeverType):
        return NEVER_TYPE
    if isinstance(obj_t, UnknownType):
        ctx.expr_error(
            node.value, "TY205", "Cannot access attribute on 'unknown' without narrowing"
        )
        return NEVER_TYPE
    if obj_t == NONE_TYPE or (isinstance(obj_t, UnionType) and NONE_TYPE in obj_t.members):
        msg = f"Cannot access attribute on possibly None {format_type(obj_t)!r}"
        ctx.expr_error(node.value, "TY206", msg)
        return NEVER_TYPE
    return resolve_attribute(obj_t, node.attr, ctx, node)


def _check_ifexp(node: ast.IfExp, ctx: CheckContext, expected: TType | None) -> TType:
    """Check conditional expression 'a if cond else b' with narrowing."""
    check_expr(node.test, ctx, None)
    t_f, e_f = extract_narrowing(
        node.test, ctx.lookup_var, lambda e: resolve_type_expr(e, ctx), ctx.type_env
    )
    t_a = check_expr(node.body, ctx.with_facts(combine_facts(ctx.facts, t_f)), expected)
    t_b = check_expr(node.orelse, ctx.with_facts(combine_facts(ctx.facts, e_f)), expected)
    return make_union(t_a, t_b)
