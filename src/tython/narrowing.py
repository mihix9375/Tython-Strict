"""Control-flow narrowing and path-termination analysis for Tython."""

import ast
from collections.abc import Callable
from dataclasses import dataclass, field

from tython._narrow_rules import canonical_key, narrow_compare_parts, narrow_isinstance
from tython.nodes import (
    BreakStmt,
    ContinueStmt,
    IfStmt,
    MatchStmt,
    RaiseStmt,
    ReturnStmt,
    Stmt,
    TryStmt,
)
from tython.subtyping import narrow_none, resolve_type
from tython.typesys import TType


@dataclass(frozen=True, slots=True)
class NarrowFacts:
    """Type overrides and guaranteed dict-key membership in a control-flow branch."""

    var_types: dict[str, TType] = field(default_factory=dict)
    dict_keys: dict[str, frozenset[str]] = field(default_factory=dict)


def empty_facts() -> NarrowFacts:
    """Return an empty NarrowFacts instance."""
    return NarrowFacts()


def combine_facts(base: NarrowFacts, extra: NarrowFacts) -> NarrowFacts:
    """Merge extra narrowing facts on top of base facts."""
    if not extra.var_types and not extra.dict_keys:
        return base
    vt = dict(base.var_types)
    vt.update(extra.var_types)
    dk = dict(base.dict_keys)
    for k, keys in extra.dict_keys.items():
        dk[k] = dk.get(k, frozenset()) | keys
    return NarrowFacts(vt, dk)


def drop_var_facts(facts: NarrowFacts, name: str) -> NarrowFacts:
    """Invalidate narrowed type and key facts mentioning variable name."""
    vt = {k: v for k, v in facts.var_types.items() if k != name}
    key_token = f"name:{name}"
    dk: dict[str, frozenset[str]] = {}
    for d_name, keys in facts.dict_keys.items():
        if d_name == name:
            continue
        filtered = frozenset(k for k in keys if k != key_token)
        if filtered:
            dk[d_name] = filtered
    return NarrowFacts(vt, dk)


def extract_narrowing(
    test: ast.expr,
    lookup_var: Callable[[str], TType | None],
    resolve_cls: Callable[[ast.expr], TType | None],
    type_env: dict[str, TType],
) -> tuple[NarrowFacts, NarrowFacts]:
    """Compute (then_facts, else_facts) implied by a boolean condition expression."""
    if isinstance(test, ast.UnaryOp) and isinstance(test.op, ast.Not):
        t_f, e_f = extract_narrowing(test.operand, lookup_var, resolve_cls, type_env)
        return e_f, t_f
    if isinstance(test, ast.BoolOp):
        return _narrow_boolop(test, lookup_var, resolve_cls, type_env)
    if isinstance(test, ast.Name):
        cur = lookup_var(test.id)
        if cur is not None:
            narrowed = narrow_none(resolve_type(cur, type_env), keep_none=False)
            if narrowed != cur:
                return NarrowFacts({test.id: narrowed}), empty_facts()
        return empty_facts(), empty_facts()
    if isinstance(test, ast.Call):
        pos, neg = narrow_isinstance(test, lookup_var, resolve_cls, type_env)
        return NarrowFacts(var_types=pos), NarrowFacts(var_types=neg)
    if isinstance(test, ast.Compare) and len(test.ops) == 1 and len(test.comparators) == 1:
        t_vt, e_vt, t_dk, e_dk = narrow_compare_parts(test, lookup_var, type_env)
        return NarrowFacts(t_vt, t_dk), NarrowFacts(e_vt, e_dk)
    return empty_facts(), empty_facts()


def _narrow_boolop(
    node: ast.BoolOp,
    lookup_var: Callable[[str], TType | None],
    resolve_cls: Callable[[ast.expr], TType | None],
    type_env: dict[str, TType],
) -> tuple[NarrowFacts, NarrowFacts]:
    """Extract sequential narrowing facts from 'and' / 'or' boolean expressions."""
    acc = empty_facts()
    is_and = isinstance(node.op, ast.And)

    def _cur_lookup(name: str) -> TType | None:
        return acc.var_types.get(name) or lookup_var(name)

    for val in node.values:
        t_f, e_f = extract_narrowing(val, _cur_lookup, resolve_cls, type_env)
        acc = combine_facts(acc, t_f if is_and else e_f)
    return (acc, empty_facts()) if is_and else (empty_facts(), acc)


def block_terminates(
    stmts: tuple[Stmt, ...],
    exhausted_matches: set[int] | frozenset[int] = frozenset(),
) -> bool:
    """Return True if control flow cannot fall off the end of stmts."""
    for stmt in stmts:
        if isinstance(stmt, (ReturnStmt, RaiseStmt, BreakStmt, ContinueStmt)):
            return True
        if isinstance(stmt, IfStmt):
            if (
                stmt.orelse
                and block_terminates(stmt.body, exhausted_matches)
                and block_terminates(stmt.orelse, exhausted_matches)
            ):
                return True
        elif isinstance(stmt, TryStmt):
            if stmt.finalbody and block_terminates(stmt.finalbody, exhausted_matches):
                return True
            if (
                block_terminates(stmt.body, exhausted_matches)
                and stmt.handlers
                and all(block_terminates(h.body, exhausted_matches) for h in stmt.handlers)
            ):
                return True
        elif isinstance(stmt, MatchStmt):
            has_catchall = any(
                c.guard is None
                and isinstance(c.pattern, ast.MatchAs)
                and c.pattern.pattern is None
                for c in stmt.cases
            )
            if (
                stmt.cases
                and (id(stmt) in exhausted_matches or has_catchall)
                and all(block_terminates(c.body, exhausted_matches) for c in stmt.cases)
            ):
                return True
    return False


__all__ = [
    "NarrowFacts",
    "block_terminates",
    "canonical_key",
    "combine_facts",
    "drop_var_facts",
    "empty_facts",
    "extract_narrowing",
]
