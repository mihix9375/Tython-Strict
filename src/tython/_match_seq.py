"""Sequence pattern matching and shared pattern types for Tython."""

import ast
from collections.abc import Callable
from dataclasses import dataclass

from tython._check_ctx import CheckContext
from tython.subtyping import resolve_type
from tython.type_ops import make_union
from tython.typesys import (
    NEVER_TYPE,
    UNKNOWN_TYPE,
    ListType,
    NeverType,
    TType,
    TupleType,
    UnionType,
    UnknownType,
)

ExprCheckFn = Callable[[ast.expr, CheckContext, TType | None], TType]


@dataclass(frozen=True, slots=True)
class MatchResult:
    """Result of matching a pattern against a target type."""

    matched: TType
    remaining: TType
    bindings: dict[str, TType]
    dict_keys: frozenset[str]


PatternFn = Callable[[ast.pattern, TType, CheckContext, ExprCheckFn], MatchResult]


def union_members(t: TType, env: dict[str, TType]) -> tuple[TType, ...]:
    """Flatten resolved union members, omitting NeverType."""
    res = resolve_type(t, env)
    if isinstance(res, NeverType):
        return ()
    if isinstance(res, UnionType):
        out: list[TType] = []
        for m in res.members:
            out.extend(union_members(m, env))
        return tuple(out)
    return (res,)


def merge_bindings(dicts: list[dict[str, TType]]) -> dict[str, TType]:
    """Merge variable bindings from multiple branches or patterns using unions."""
    keys: set[str] = set()
    for d in dicts:
        keys |= d.keys()
    return {k: make_union(*(d[k] for d in dicts if k in d)) for k in keys}


def match_sequence(
    pat: ast.MatchSequence,
    target: TType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> MatchResult:
    """Match sequence patterns against tuples, lists, and unknown."""
    matched: list[TType] = []
    rem: list[TType] = []
    bind_list: list[dict[str, TType]] = []
    pats = pat.patterns
    star_i = next((i for i, p in enumerate(pats) if isinstance(p, ast.MatchStar)), None)
    for m in union_members(target, ctx.type_env):
        if isinstance(m, TupleType) and not m.variadic:
            res = _match_fixed_tuple(pats, star_i, m, ctx, check_expr, analyze)
            if res is None:
                rem.append(m)
            else:
                ok_exh, binds = res
                matched.append(m)
                bind_list.append(binds)
                if not ok_exh:
                    rem.append(m)
        elif isinstance(m, (TupleType, ListType, UnknownType)):
            et = _seq_elem_type(m)
            binds, ok = _match_var_seq(pats, et, ctx, check_expr, analyze)
            if ok:
                matched.append(ListType(UNKNOWN_TYPE) if isinstance(m, UnknownType) else m)
                bind_list.append(binds)
            is_wild = (
                len(pats) == 1
                and isinstance(pats[0], ast.MatchStar)
                and not isinstance(m, UnknownType)
            )
            if not (ok and is_wild):
                rem.append(m)
        else:
            rem.append(m)
    return MatchResult(
        make_union(*matched), make_union(*rem), merge_bindings(bind_list), frozenset()
    )


def _seq_elem_type(m: TupleType | ListType | UnknownType) -> TType:
    """Return element type for ListType, variadic TupleType, or UnknownType."""
    if isinstance(m, ListType):
        return m.elem
    if isinstance(m, TupleType):
        return m.elems[0] if m.elems else UNKNOWN_TYPE
    return UNKNOWN_TYPE


def _match_var_seq(
    pats: list[ast.pattern],
    et: TType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> tuple[dict[str, TType], bool]:
    """Match a variable-length sequence pattern against element type et."""
    binds: dict[str, TType] = {}
    for sub in pats:
        if isinstance(sub, ast.MatchStar):
            if sub.name is not None:
                binds[sub.name] = ListType(et)
        else:
            sr = analyze(sub, et, ctx, check_expr)
            if sr.matched == NEVER_TYPE:
                return {}, False
            binds.update(sr.bindings)
    return binds, True


def _match_fixed_tuple(
    pats: list[ast.pattern],
    star_i: int | None,
    tup: TupleType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> tuple[bool, dict[str, TType]] | None:
    """Match sequence pattern against a fixed-length TupleType."""
    elems = tup.elems
    if star_i is None:
        if len(pats) != len(elems):
            return None
        pairs = list(zip(pats, elems, strict=True))
        mid: tuple[TType, ...] = ()
    else:
        min_len = len(pats) - 1
        if len(elems) < min_len:
            return None
        mid_end = len(elems) - (min_len - star_i)
        pairs = list(zip(pats[:star_i], elems[:star_i], strict=True)) + list(
            zip(pats[star_i + 1 :], elems[mid_end:], strict=True)
        )
        mid = elems[star_i:mid_end]
    binds: dict[str, TType] = {}
    all_exh = True
    for sub, et in pairs:
        sr = analyze(sub, et, ctx, check_expr)
        if sr.matched == NEVER_TYPE:
            return None
        binds.update(sr.bindings)
        all_exh = all_exh and sr.remaining == NEVER_TYPE
    if star_i is not None:
        sp = pats[star_i]
        if isinstance(sp, ast.MatchStar) and sp.name is not None:
            binds[sp.name] = ListType(make_union(*mid) if mid else NEVER_TYPE)
    return all_exh, binds
