"""Variable declaration and assignment checking for Tython."""

import ast

from tython._assign_sub import check_assign_subscript
from tython._builtin_types import resolve_attribute
from tython._check_ctx import CheckContext
from tython._expr_checker import check_expr
from tython._ops_checker import check_bin_op
from tython.binder import Symbol, resolve_type_node
from tython.narrowing import drop_var_facts
from tython.nodes import AssignStmt, VarDeclStmt
from tython.subtyping import is_assignable, resolve_type
from tython.type_ops import format_type
from tython.typesys import (
    NONE_TYPE,
    UNKNOWN_TYPE,
    NeverType,
    TType,
    TupleType,
    UnionType,
    UnknownType,
)

_AUG_OPS: dict[str, ast.operator] = {
    "+=": ast.Add(), "-=": ast.Sub(), "*=": ast.Mult(), "/=": ast.Div(),
    "//=": ast.FloorDiv(), "%=": ast.Mod(), "**=": ast.Pow(),
    "&=": ast.BitAnd(), "|=": ast.BitOr(), "^=": ast.BitXor(),
    ">>=": ast.RShift(), "<<=": ast.LShift(),
}


def check_var_decl(stmt: VarDeclStmt, ctx: CheckContext) -> CheckContext:
    """Check a const/let/typed declaration and register it in ctx.scope."""
    ann_t = (
        resolve_type_node(stmt.type_ann, ctx.type_env, ctx.diagnostics, ctx.filename)
        if stmt.type_ann is not None
        else None
    )
    if stmt.value is not None:
        val_t = check_expr(stmt.value, ctx, ann_t)
        if ann_t is not None:
            if not is_assignable(val_t, ann_t, ctx.type_env):
                msg = f"Cannot assign {format_type(val_t)!r} to {format_type(ann_t)!r}"
                ctx.expr_error(stmt.value, "TY204", msg)
            var_t = ann_t
        else:
            var_t = val_t
    else:
        var_t = ann_t if ann_t is not None else UNKNOWN_TYPE

    ctx.var_types[id(stmt)] = var_t
    sym = Symbol(
        stmt.name, var_t, stmt.kind, stmt.line, stmt.col, is_private=stmt.is_private
    )
    if not ctx.scope.define(sym):
        ctx.error(stmt.line, stmt.col, "TY101", f"Duplicate variable {stmt.name!r} in scope")
    return ctx


def check_assign(stmt: AssignStmt, ctx: CheckContext) -> CheckContext:
    """Check reassignment, augmented assignment, attribute/subscript, or tuple unpacking."""
    target = stmt.target
    if isinstance(target, ast.Name):
        return _assign_name(target, stmt, ctx)
    if isinstance(target, ast.Attribute):
        _assign_attr(target, stmt, ctx)
        return ctx
    if isinstance(target, ast.Subscript):
        return check_assign_subscript(target, stmt, ctx, check_expr)
    if isinstance(target, (ast.Tuple, ast.List)):
        val_t = resolve_type(check_expr(stmt.value, ctx, None), ctx.type_env)
        return _assign_unpack(target, val_t, stmt, ctx)
    check_expr(stmt.value, ctx, None)
    ctx.error(stmt.line, stmt.col, "TY204", "Unsupported assignment target")
    return ctx


def _assign_name(target: ast.Name, stmt: AssignStmt, ctx: CheckContext) -> CheckContext:
    """Check assignment or augmented assignment to a variable name."""
    sym = ctx.scope.lookup(target.id)
    if sym is None:
        check_expr(stmt.value, ctx, None)
        ctx.error(stmt.line, stmt.col, "TY202", f"Undeclared variable {target.id!r}")
        return ctx
    if sym.kind == "const" or sym.kind not in ("let", "param"):
        check_expr(stmt.value, ctx, None)
        ctx.error(stmt.line, stmt.col, "TY203", f"Cannot reassign {sym.kind} {target.id!r}")
        return ctx

    if stmt.op is None:
        val_t = check_expr(stmt.value, ctx, sym.type)
        if not is_assignable(val_t, sym.type, ctx.type_env):
            msg = f"Cannot assign {format_type(val_t)!r} to {target.id!r} ({format_type(sym.type)})"
            ctx.expr_error(stmt.value, "TY204", msg)
    else:
        cur_t = ctx.lookup_var(target.id) or sym.type
        val_t = check_expr(stmt.value, ctx, None)
        ast_op = _AUG_OPS.get(stmt.op)
        res_t = check_bin_op(ast_op, cur_t, val_t, stmt.value, ctx) if ast_op else UNKNOWN_TYPE
        if not is_assignable(res_t, sym.type, ctx.type_env):
            ctx.expr_error(stmt.value, "TY204", "Augmented assignment type mismatch")
    return ctx.with_facts(drop_var_facts(ctx.facts, target.id))


def _check_target_usable(obj_t: TType, node: ast.AST, ctx: CheckContext) -> TType | None:
    """Ensure assignment receiver is not unknown or possibly None."""
    if isinstance(obj_t, UnknownType):
        ctx.expr_error(node, "TY205", "Cannot mutate 'unknown' without narrowing")
        return None
    if obj_t == NONE_TYPE or (isinstance(obj_t, UnionType) and NONE_TYPE in obj_t.members):
        ctx.expr_error(node, "TY206", "Cannot mutate possibly None value")
        return None
    return obj_t


def _assign_attr(target: ast.Attribute, stmt: AssignStmt, ctx: CheckContext) -> None:
    """Check attribute assignment target.attr = value."""
    obj_t = _check_target_usable(
        resolve_type(check_expr(target.value, ctx, None), ctx.type_env), target.value, ctx
    )
    if obj_t is None:
        check_expr(stmt.value, ctx, None)
        return
    attr_t = resolve_attribute(obj_t, target.attr, ctx, target)
    if isinstance(attr_t, NeverType):
        check_expr(stmt.value, ctx, None)
        return
    val_t = check_expr(stmt.value, ctx, attr_t)
    if not is_assignable(val_t, attr_t, ctx.type_env):
        msg = f"Attribute {target.attr!r} expects {format_type(attr_t)!r}"
        ctx.expr_error(stmt.value, "TY204", msg)


def _assign_unpack(
    target: ast.Tuple | ast.List, val_t: TType, stmt: AssignStmt, ctx: CheckContext
) -> CheckContext:
    """Check tuple/list unpacking assignment."""
    is_fixed = isinstance(val_t, TupleType) and not val_t.variadic
    elem_ts = (
        val_t.elems
        if is_fixed and len(val_t.elems) == len(target.elts)
        else tuple(UNKNOWN_TYPE for _ in target.elts)
    )
    cur = ctx
    for sub, et in zip(target.elts, elem_ts, strict=True):
        if isinstance(sub, ast.Name):
            sym = cur.scope.lookup(sub.id)
            if sym is None:
                cur.error(stmt.line, stmt.col, "TY202", f"Undeclared variable {sub.id!r}")
            elif sym.kind == "const":
                cur.error(stmt.line, stmt.col, "TY203", f"Cannot reassign const {sub.id!r}")
            elif not is_assignable(et, sym.type, cur.type_env):
                cur.error(stmt.line, stmt.col, "TY204", f"Incompatible unpack type for {sub.id!r}")
            cur = cur.with_facts(drop_var_facts(cur.facts, sub.id))
    return cur
