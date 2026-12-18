"""Type checking and exhaustiveness analysis for Tython match / case statements."""

import ast
from collections.abc import Callable

from tython._builtin_types import resolve_type_expr
from tython._check_ctx import CheckContext
from tython._expr_checker import check_expr
from tython._match_patterns import analyze_pattern
from tython.binder import Scope, Symbol
from tython.narrowing import (
    NarrowFacts,
    combine_facts,
    drop_var_facts,
    extract_narrowing,
)
from tython.nodes import AssignStmt, IfStmt, MatchStmt, Stmt, WhileStmt
from tython.subtyping import resolve_type
from tython.type_ops import format_type
from tython.typesys import NeverType

BlockCheckFn = Callable[[tuple[Stmt, ...], CheckContext], CheckContext]


def check_match_stmt(
    stmt: MatchStmt, ctx: CheckContext, check_block: BlockCheckFn
) -> CheckContext:
    """Check a MatchStmt, narrow subject and pattern bindings, and verify exhaustiveness."""
    subj_t = resolve_type(check_expr(stmt.subject, ctx, None), ctx.type_env)
    remaining = subj_t
    subj_name = stmt.subject.id if isinstance(stmt.subject, ast.Name) else None
    assigned: set[str] = set()

    for case in stmt.cases:
        res = analyze_pattern(case.pattern, remaining, ctx, check_expr)
        case_scope = Scope(ctx.scope)
        for b_name, b_type in res.bindings.items():
            case_scope.define(Symbol(b_name, b_type, "let", case.line, case.col))

        vt = dict(ctx.facts.var_types)
        dk = dict(ctx.facts.dict_keys)
        if subj_name is not None:
            vt[subj_name] = res.matched
            if res.dict_keys:
                dk[subj_name] = dk.get(subj_name, frozenset()) | res.dict_keys

        case_ctx = ctx.with_scope(case_scope, NarrowFacts(vt, dk))
        if case.guard is not None:
            check_expr(case.guard, case_ctx, None)
            then_f, _ = extract_narrowing(
                case.guard,
                case_ctx.lookup_var,
                lambda e, c=case_ctx: resolve_type_expr(e, c),
                ctx.type_env,
            )
            case_ctx = case_ctx.with_facts(combine_facts(case_ctx.facts, then_f))
        else:
            remaining = res.remaining

        check_block(case.body, case_ctx)
        assigned |= _assigned_names(case.body)

    if not isinstance(remaining, NeverType):
        msg = f"Non-exhaustive match; unhandled type: {format_type(remaining)}"
        ctx.error(stmt.line, stmt.col, "TY210", msg)
    else:
        ctx.exhausted_matches.add(id(stmt))

    facts = ctx.facts
    for name in assigned:
        facts = drop_var_facts(facts, name)
    return ctx.with_facts(facts)


def _assigned_names(stmts: tuple[Stmt, ...]) -> set[str]:
    """Collect variable names reassigned inside a block."""
    names: set[str] = set()
    for s in stmts:
        if isinstance(s, AssignStmt) and isinstance(s.target, ast.Name):
            names.add(s.target.id)
        elif isinstance(s, IfStmt):
            names |= _assigned_names(s.body) | _assigned_names(s.orelse)
        elif isinstance(s, WhileStmt):
            names |= _assigned_names(s.body)
        elif isinstance(s, MatchStmt):
            for c in s.cases:
                names |= _assigned_names(c.body)
    return names
