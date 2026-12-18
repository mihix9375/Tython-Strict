"""Mapping and class pattern matching for Tython match statements."""

import ast

from tython._builtin_types import resolve_type_expr
from tython._check_ctx import CheckContext
from tython._match_seq import (
    ExprCheckFn,
    MatchResult,
    PatternFn,
    merge_bindings,
    union_members,
)
from tython._narrow_rules import canonical_key, filter_type
from tython._type_subst import collect_class_members
from tython.subtyping import resolve_type
from tython.type_ops import make_union
from tython.typesys import (
    NEVER_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    DictType,
    FieldSpec,
    TType,
    TypedDictShape,
    UnknownType,
)


def match_mapping(
    pat: ast.MatchMapping,
    target: TType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> MatchResult:
    """Match mapping patterns against TypedDictShape unions, DictType, and unknown."""
    env = ctx.type_env
    g_keys = frozenset(ck for ke in pat.keys if (ck := canonical_key(ke)) is not None)
    key_strs: list[str | None] = []
    for ke in pat.keys:
        if isinstance(ke, ast.Constant) and isinstance(ke.value, str):
            key_strs.append(ke.value)
        else:
            if not isinstance(ke, ast.Constant):
                check_expr(ke, ctx, None)
            key_strs.append(None)

    matched: list[TType] = []
    rem: list[TType] = []
    bind_list: list[dict[str, TType]] = []
    for m in union_members(target, env):
        if isinstance(m, TypedDictShape):
            res = _match_shape(m, key_strs, pat.patterns, pat.rest, ctx, check_expr, analyze)
            if res is None:
                rem.append(m)
            else:
                rem_shape, binds = res
                matched.append(m)
                bind_list.append(binds)
                if rem_shape is not None:
                    rem.append(rem_shape)
        elif isinstance(m, (DictType, UnknownType)):
            vt = resolve_type(m.value, env) if isinstance(m, DictType) else UNKNOWN_TYPE
            binds, ok = _match_open_dict(pat, vt, m, ctx, check_expr, analyze)
            if ok:
                matched.append(m if isinstance(m, DictType) else DictType(STR_TYPE, UNKNOWN_TYPE))
                bind_list.append(binds)
            rem.append(m)
        else:
            rem.append(m)
    return MatchResult(make_union(*matched), make_union(*rem), merge_bindings(bind_list), g_keys)


def _match_open_dict(
    pat: ast.MatchMapping,
    vt: TType,
    m: DictType | UnknownType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> tuple[dict[str, TType], bool]:
    """Match a mapping pattern against a homogeneous DictType or UnknownType."""
    binds: dict[str, TType] = {}
    for vp in pat.patterns:
        sr = analyze(vp, vt, ctx, check_expr)
        if sr.matched == NEVER_TYPE and not isinstance(m, UnknownType):
            return {}, False
        binds.update(sr.bindings)
    if pat.rest is not None:
        binds[pat.rest] = m if isinstance(m, DictType) else DictType(STR_TYPE, UNKNOWN_TYPE)
    return binds, True


def _match_shape(
    shape: TypedDictShape,
    key_strs: list[str | None],
    val_pats: list[ast.pattern],
    rest: str | None,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> tuple[TypedDictShape | None, dict[str, TType]] | None:
    """Match a mapping pattern against a single TypedDictShape."""
    env = ctx.type_env
    f_map = {f.name: f for f in shape.fields}
    binds: dict[str, TType] = {}
    has_optional = False
    partial: list[tuple[str, TType]] = []
    for k_str, vp in zip(key_strs, val_pats, strict=True):
        if k_str is None or k_str not in f_map:
            return None
        spec = f_map[k_str]
        sr = analyze(vp, resolve_type(spec.type, env), ctx, check_expr)
        if sr.matched == NEVER_TYPE:
            return None
        binds.update(sr.bindings)
        if not spec.required:
            has_optional = True
        elif sr.remaining != NEVER_TYPE:
            partial.append((k_str, sr.remaining))
    if rest is not None:
        used = {k for k in key_strs if k is not None}
        rest_ts = [resolve_type(f.type, env) for f in shape.fields if f.name not in used]
        binds[rest] = DictType(STR_TYPE, make_union(*rest_ts) if rest_ts else UNKNOWN_TYPE)
    if has_optional or len(partial) >= 2:
        return shape, binds
    if len(partial) == 1:
        p_key, p_rem = partial[0]
        new_fields = tuple(
            FieldSpec(f.name, p_rem, f.required) if f.name == p_key else f for f in shape.fields
        )
        return TypedDictShape(None, new_fields), binds
    return None, binds


def match_class(
    pat: ast.MatchClass,
    target: TType,
    ctx: CheckContext,
    check_expr: ExprCheckFn,
    analyze: PatternFn,
) -> MatchResult:
    """Match a class pattern (e.g. int(), MyClass(x, y=z))."""
    env = ctx.type_env
    cls_t = resolve_type_expr(pat.cls, ctx)
    if cls_t is None:
        check_expr(pat.cls, ctx, None)
        return MatchResult(NEVER_TYPE, target, {}, frozenset())
    matched = filter_type(target, cls_t, env, keep=True)
    if not pat.patterns and not pat.kwd_patterns:
        return MatchResult(matched, filter_type(target, cls_t, env, keep=False), {}, frozenset())

    all_exh = True
    bind_list: list[dict[str, TType]] = []
    if isinstance(cls_t, ClassType):
        dc_params = ctx.dataclass_params.get(cls_t.name)
        pos_ts = [p.type for p in dc_params] if dc_params else [a.type for a in cls_t.attrs]
        attrs, methods = collect_class_members(cls_t, env)
        for idx, sub_p in enumerate(pat.patterns):
            ft = pos_ts[idx] if idx < len(pos_ts) else UNKNOWN_TYPE
            sr = analyze(sub_p, ft, ctx, check_expr)
            bind_list.append(sr.bindings)
            all_exh = all_exh and sr.remaining == NEVER_TYPE
        for attr, sub_p in zip(pat.kwd_attrs, pat.kwd_patterns, strict=True):
            ft = (
                attrs[attr].type
                if attr in attrs
                else (methods[attr].ret if attr in methods else UNKNOWN_TYPE)
            )
            sr = analyze(sub_p, ft, ctx, check_expr)
            bind_list.append(sr.bindings)
            all_exh = all_exh and sr.remaining == NEVER_TYPE
    else:
        sub_t = matched if matched != NEVER_TYPE else cls_t
        for sub_p in pat.patterns:
            sr = analyze(sub_p, sub_t, ctx, check_expr)
            bind_list.append(sr.bindings)
            all_exh = all_exh and sr.remaining == NEVER_TYPE
        if pat.kwd_patterns:
            all_exh = False
    rem = filter_type(target, cls_t, env, keep=False) if all_exh else target
    return MatchResult(matched, rem, merge_bindings(bind_list), frozenset())
