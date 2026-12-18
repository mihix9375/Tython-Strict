"""Core pattern analysis dispatch for Tython match statements."""

import ast

from tython._check_ctx import CheckContext
from tython._match_map import match_class, match_mapping
from tython._match_seq import (
    ExprCheckFn,
    MatchResult,
    match_sequence,
    merge_bindings,
    union_members,
)
from tython._narrow_rules import filter_type
from tython.subtyping import resolve_type
from tython.type_ops import make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    FLOAT_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    LiteralType,
    TType,
    UnknownType,
)


def analyze_pattern(
    pat: ast.pattern, target: TType, ctx: CheckContext, check_expr: ExprCheckFn
) -> MatchResult:
    """Analyze pattern against target, returning matched, remaining, bindings, and dict_keys."""
    env = ctx.type_env
    if isinstance(pat, ast.MatchAs):
        if pat.pattern is None:
            binds = {pat.name: target} if pat.name is not None else {}
            return MatchResult(target, NEVER_TYPE, binds, frozenset())
        sub = analyze_pattern(pat.pattern, target, ctx, check_expr)
        binds = dict(sub.bindings)
        if pat.name is not None:
            binds[pat.name] = sub.matched
        return MatchResult(sub.matched, sub.remaining, binds, sub.dict_keys)
    if isinstance(pat, ast.MatchSingleton):
        return _match_singleton(pat.value, target, env)
    if isinstance(pat, ast.MatchValue):
        return _match_value(pat.value, target, ctx, check_expr)
    if isinstance(pat, ast.MatchOr):
        return _match_or(pat.patterns, target, ctx, check_expr)
    if isinstance(pat, ast.MatchClass):
        return match_class(pat, target, ctx, check_expr, analyze_pattern)
    if isinstance(pat, ast.MatchSequence):
        return match_sequence(pat, target, ctx, check_expr, analyze_pattern)
    if isinstance(pat, ast.MatchMapping):
        return match_mapping(pat, target, ctx, check_expr, analyze_pattern)
    return MatchResult(target, target, {}, frozenset())


def _match_singleton(val: object, target: TType, env: dict[str, TType]) -> MatchResult:
    """Match None, True, or False singleton patterns with bool literal subtraction."""
    matched: list[TType] = []
    rem: list[TType] = []
    for m in union_members(target, env):
        if val is None:
            if m == NONE_TYPE:
                matched.append(NONE_TYPE)
            elif isinstance(m, UnknownType):
                matched.append(NONE_TYPE)
                rem.append(m)
            else:
                rem.append(m)
        elif isinstance(val, bool):
            lit = LiteralType(val)
            if m == BOOL_TYPE:
                matched.append(lit)
                rem.append(LiteralType(not val))
            elif isinstance(m, LiteralType) and isinstance(m.value, bool):
                if m.value is val:
                    matched.append(lit)
                else:
                    rem.append(m)
            elif isinstance(m, UnknownType):
                matched.append(lit)
                rem.append(m)
            else:
                rem.append(m)
    return MatchResult(make_union(*matched), make_union(*rem), {}, frozenset())


def _extract_literal(expr: ast.expr) -> int | str | bytes | bool | None:
    """Extract a constant int/str/bytes/bool literal from MatchValue.value, or None."""
    if isinstance(expr, ast.Constant) and isinstance(expr.value, (int, str, bytes, bool)):
        return expr.value
    if (
        isinstance(expr, ast.UnaryOp)
        and isinstance(expr.op, ast.USub)
        and isinstance(expr.operand, ast.Constant)
        and isinstance(expr.operand.value, int)
        and not isinstance(expr.operand.value, bool)
    ):
        return -expr.operand.value
    return None


def _match_value(
    expr: ast.expr, target: TType, ctx: CheckContext, check_expr: ExprCheckFn
) -> MatchResult:
    """Match literal or expression value patterns."""
    env = ctx.type_env
    lit_val = _extract_literal(expr)
    if lit_val is None:
        val_t = resolve_type(check_expr(expr, ctx, None), env)
        return MatchResult(filter_type(target, val_t, env, keep=True), target, {}, frozenset())
    if isinstance(lit_val, bool):
        return _match_singleton(lit_val, target, env)
    matched: list[TType] = []
    rem: list[TType] = []
    if isinstance(lit_val, bytes):
        for m in union_members(target, env):
            if m == BYTES_TYPE or isinstance(m, UnknownType):
                matched.append(BYTES_TYPE)
            rem.append(m)
        return MatchResult(make_union(*matched), make_union(*rem), {}, frozenset())

    lit_t = LiteralType(lit_val)
    for m in union_members(target, env):
        if isinstance(m, LiteralType) and type(m.value) is type(lit_val) and m.value == lit_val:
            matched.append(lit_t)
        elif (
            (isinstance(lit_val, int) and m in (INT_TYPE, FLOAT_TYPE))
            or (isinstance(lit_val, str) and m == STR_TYPE)
            or isinstance(m, UnknownType)
        ):
            matched.append(lit_t)
            rem.append(m)
        else:
            rem.append(m)
    return MatchResult(make_union(*matched), make_union(*rem), {}, frozenset())


def _match_or(
    patterns: list[ast.pattern], target: TType, ctx: CheckContext, check_expr: ExprCheckFn
) -> MatchResult:
    """Match an OR pattern (A | B), unioning bindings and subtracting sequentially."""
    m_parts: list[TType] = []
    bind_list: list[dict[str, TType]] = []
    key_sets: list[frozenset[str]] = []
    cur_rem = target
    for p in patterns:
        res_m = analyze_pattern(p, target, ctx, check_expr)
        m_parts.append(res_m.matched)
        bind_list.append(res_m.bindings)
        key_sets.append(res_m.dict_keys)
        cur_rem = analyze_pattern(p, cur_rem, ctx, check_expr).remaining
    common_keys = frozenset.intersection(*key_sets) if key_sets else frozenset()
    return MatchResult(
        make_union(*m_parts), cur_rem, merge_bindings(bind_list), common_keys
    )
