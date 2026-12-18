"""Control-flow statement checking (if, while, for, try) for Tython."""

import ast
from collections.abc import Callable

from tython._builtin_calls import iter_elem_type
from tython._builtin_types import resolve_type_expr
from tython._check_ctx import CheckContext
from tython._expr_checker import check_expr
from tython.binder import Scope, Symbol
from tython.narrowing import block_terminates, combine_facts, drop_var_facts, extract_narrowing
from tython.nodes import AssignStmt, ForStmt, IfStmt, Stmt, TryStmt, WhileStmt
from tython.subtyping import is_assignable, resolve_type
from tython.typesys import UNKNOWN_TYPE, ClassType, TType, TupleType

BlockCheckFn = Callable[[tuple[Stmt, ...], CheckContext], CheckContext]


def check_if_stmt(stmt: IfStmt, ctx: CheckContext, check_block: BlockCheckFn) -> CheckContext:
    """Check if/elif/else branches and apply early-exit narrowing when one branch exits."""
    check_expr(stmt.test, ctx, None)
    then_f, else_f = extract_narrowing(
        stmt.test, ctx.lookup_var, lambda e: resolve_type_expr(e, ctx), ctx.type_env
    )
    check_block(stmt.body, ctx.with_facts(combine_facts(ctx.facts, then_f)))
    if stmt.orelse:
        check_block(stmt.orelse, ctx.with_facts(combine_facts(ctx.facts, else_f)))

    then_term = block_terminates(stmt.body)
    else_term = bool(stmt.orelse) and block_terminates(stmt.orelse)
    if then_term and not else_term:
        return ctx.with_facts(combine_facts(ctx.facts, else_f))
    if else_term and not then_term:
        return ctx.with_facts(combine_facts(ctx.facts, then_f))
    facts = ctx.facts
    for name in _assigned_names(stmt.body) | _assigned_names(stmt.orelse):
        facts = drop_var_facts(facts, name)
    return ctx.with_facts(facts)


def check_while_stmt(stmt: WhileStmt, ctx: CheckContext, check_block: BlockCheckFn) -> CheckContext:
    """Check while loop test and body."""
    check_expr(stmt.test, ctx, None)
    then_f, _ = extract_narrowing(
        stmt.test, ctx.lookup_var, lambda e: resolve_type_expr(e, ctx), ctx.type_env
    )
    check_block(stmt.body, ctx.with_facts(combine_facts(ctx.facts, then_f)))
    facts = ctx.facts
    for name in _assigned_names(stmt.body):
        facts = drop_var_facts(facts, name)
    return ctx.with_facts(facts)


def check_for_stmt(stmt: ForStmt, ctx: CheckContext, check_block: BlockCheckFn) -> CheckContext:
    """Check for loop iterable, bind loop target, and check body."""
    iter_t = check_expr(stmt.iter_expr, ctx, None)
    elem_t = iter_elem_type(iter_t, ctx, stmt.iter_expr)
    _bind_loop_target(stmt.target, elem_t, ctx, stmt.line, stmt.col)
    check_block(stmt.body, ctx)
    return ctx


def _bind_loop_target(
    target: ast.expr, elem_t: TType, ctx: CheckContext, line: int, col: int
) -> None:
    """Bind or validate a for-loop target variable."""
    if isinstance(target, ast.Name):
        existing = ctx.scope.lookup_local(target.id)
        if existing is None:
            ctx.scope.define(Symbol(target.id, elem_t, "let", line, col))
        elif existing.kind == "const":
            ctx.error(line, col, "TY203", f"Cannot use const variable {target.id!r} as loop target")
        elif not is_assignable(elem_t, existing.type, ctx.type_env):
            ctx.error(line, col, "TY204", f"Loop target {target.id!r} type mismatch")
    elif isinstance(target, (ast.Tuple, ast.List)):
        res = resolve_type(elem_t, ctx.type_env)
        if isinstance(res, TupleType) and len(res.elems) == len(target.elts):
            for sub, st in zip(target.elts, res.elems, strict=True):
                _bind_loop_target(sub, st, ctx, line, col)
        else:
            for sub in target.elts:
                _bind_loop_target(sub, UNKNOWN_TYPE, ctx, line, col)


def check_try_stmt(stmt: TryStmt, ctx: CheckContext, check_block: BlockCheckFn) -> CheckContext:
    """Check try/except/finally blocks and forbid bare except (TY302)."""
    check_block(stmt.body, ctx)
    for h in stmt.handlers:
        exc_t: TType = ClassType("Exception", (), ())
        if h.exc_type is None:
            ctx.error(h.line, h.col, "TY302", "Bare 'except:' is forbidden; specify exception type")
        else:
            exc_t = check_expr(h.exc_type, ctx, None)
        h_ctx = ctx.with_scope(Scope(ctx.scope))
        if h.name is not None:
            h_ctx.scope.define(Symbol(h.name, exc_t, "let", h.line, h.col))
        check_block(h.body, h_ctx)
    if stmt.finalbody:
        check_block(stmt.finalbody, ctx)
    return ctx


def _assigned_names(stmts: tuple[Stmt, ...]) -> set[str]:
    """Collect variable names reassigned inside a statement block."""
    names: set[str] = set()
    for s in stmts:
        if isinstance(s, AssignStmt) and isinstance(s.target, ast.Name):
            names.add(s.target.id)
        elif isinstance(s, IfStmt):
            names |= _assigned_names(s.body) | _assigned_names(s.orelse)
        elif isinstance(s, WhileStmt):
            names |= _assigned_names(s.body)
    return names
