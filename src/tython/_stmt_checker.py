"""Statement checking dispatch for Tython."""

from tython._assign_checker import check_assign, check_var_decl
from tython._check_ctx import CheckContext
from tython._ctrl_checker import check_for_stmt, check_if_stmt, check_try_stmt, check_while_stmt
from tython._decl_checker import check_class_def, check_func_def, check_interface_def
from tython._expr_checker import check_expr
from tython._import_bind import bind_import_stmt
from tython._match_checker import check_match_stmt
from tython.binder import Symbol, resolve_func_type, resolve_type_node
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.nodes import (
    AssignStmt,
    BreakStmt,
    ContinueStmt,
    ExprStmt,
    ForStmt,
    IfStmt,
    ImportFromStmt,
    ImportStmt,
    MatchStmt,
    PassStmt,
    RaiseStmt,
    ReturnStmt,
    Stmt,
    TryStmt,
    TypeAliasStmt,
    VarDeclStmt,
    WhileStmt,
)
from tython.subtyping import is_assignable
from tython.type_ops import format_type
from tython.typesys import NONE_TYPE, UNKNOWN_TYPE


def check_block(stmts: tuple[Stmt, ...], ctx: CheckContext) -> CheckContext:
    """Check a sequence of statements, propagating early-exit narrowing facts."""
    cur = ctx
    for stmt in stmts:
        cur = check_stmt(stmt, cur)
    return cur


def check_stmt(stmt: Stmt, ctx: CheckContext) -> CheckContext:
    """Check a single Tython statement and return updated checking context."""
    if isinstance(stmt, VarDeclStmt):
        return check_var_decl(stmt, ctx)
    if isinstance(stmt, AssignStmt):
        return check_assign(stmt, ctx)
    if isinstance(stmt, ReturnStmt):
        _check_return(stmt, ctx)
        return ctx
    if isinstance(stmt, RaiseStmt):
        if stmt.exc is not None:
            check_expr(stmt.exc, ctx, None)
        return ctx
    if isinstance(stmt, ExprStmt):
        check_expr(stmt.value, ctx, None)
        return ctx
    if isinstance(stmt, IfStmt):
        return check_if_stmt(stmt, ctx, check_block)
    if isinstance(stmt, WhileStmt):
        return check_while_stmt(stmt, ctx, check_block)
    if isinstance(stmt, ForStmt):
        return check_for_stmt(stmt, ctx, check_block)
    if isinstance(stmt, TryStmt):
        return check_try_stmt(stmt, ctx, check_block)
    if isinstance(stmt, MatchStmt):
        return check_match_stmt(stmt, ctx, check_block)
    if isinstance(stmt, FuncDef):
        if ctx.scope.lookup_local(stmt.name) is None:
            fn_t = resolve_func_type(stmt, ctx.type_env, [], ctx.filename)
            ctx.scope.define(Symbol(stmt.name, fn_t, "func", stmt.line, stmt.col))
        check_func_def(stmt, ctx, check_block)
        return ctx
    if isinstance(stmt, ClassDef):
        check_class_def(stmt, ctx, check_block)
        return ctx
    if isinstance(stmt, InterfaceDef):
        check_interface_def(stmt, ctx)
        return ctx
    if isinstance(stmt, TypeAliasStmt):
        if stmt.name not in ctx.type_env:
            resolved = resolve_type_node(
                stmt.value, ctx.type_env, ctx.diagnostics, ctx.filename,
                frozenset(stmt.type_params), alias_name=stmt.name,
            )
            ctx.type_env[stmt.name] = resolved
            ctx.scope.define(Symbol(stmt.name, resolved, "type_alias", stmt.line, stmt.col))
        return ctx
    if isinstance(stmt, (ImportStmt, ImportFromStmt)):
        bind_import_stmt(
            stmt, ctx.scope, ctx.type_env, ctx.diagnostics, ctx.filename, ctx.loader
        )
        return ctx
    if isinstance(stmt, (PassStmt, BreakStmt, ContinueStmt)):
        return ctx
    return ctx


def _check_return(stmt: ReturnStmt, ctx: CheckContext) -> None:
    """Validate ReturnStmt against enclosing function return type."""
    ret = ctx.ret_type
    if ret is None:
        ctx.error(stmt.line, stmt.col, "TY204", "'return' outside function")
        return
    if stmt.value is None:
        if ret not in (NONE_TYPE, UNKNOWN_TYPE):
            msg = f"Missing return value; expected {format_type(ret)!r}"
            ctx.error(stmt.line, stmt.col, "TY204", msg)
        return
    val_t = check_expr(stmt.value, ctx, ret)
    if ret == NONE_TYPE:
        ctx.expr_error(stmt.value, "TY204", "Function returning None cannot return a value")
        return
    if not is_assignable(val_t, ret, ctx.type_env):
        ctx.expr_error(
            stmt.value, "TY204",
            f"Return type {format_type(val_t)!r} incompatible with {format_type(ret)!r}",
        )
