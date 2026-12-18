"""Composite, structural, and nominal subtyping helpers for tython.subtyping."""

from collections.abc import Callable

from tython.typesys import (
    ClassType,
    FieldSpec,
    FuncType,
    InterfaceType,
    TType,
    TupleType,
    TypeRef,
)

AssignFn = Callable[[TType, TType, dict[str, TType], frozenset[tuple[int, int]]], bool]
ResolveFn = Callable[[TType, dict[str, TType]], TType]


def tuple_assignable(
    src: TupleType,
    dst: TupleType,
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
    check: AssignFn,
) -> bool:
    """Check fixed and variadic tuple assignability."""
    if src.variadic and dst.variadic:
        return (
            len(src.elems) == 1
            and len(dst.elems) == 1
            and check(src.elems[0], dst.elems[0], env, visited)
        )
    if not src.variadic and dst.variadic:
        return len(dst.elems) == 1 and all(check(s, dst.elems[0], env, visited) for s in src.elems)
    if src.variadic:
        return False
    return len(src.elems) == len(dst.elems) and all(
        check(s, d, env, visited) for s, d in zip(src.elems, dst.elems, strict=True)
    )


def fields_assignable(
    src_fields: tuple[FieldSpec, ...],
    dst_fields: tuple[FieldSpec, ...],
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
    check: AssignFn,
) -> bool:
    """Check structural field compatibility for TypedDictShape and InterfaceType."""
    src_map = {f.name: f for f in src_fields}
    for df in dst_fields:
        sf = src_map.get(df.name)
        if sf is None:
            if df.required:
                return False
            continue
        if df.required and not sf.required:
            return False
        if not check(sf.type, df.type, env, visited):
            return False
    return True


def _strip_self(fn: FuncType) -> FuncType:
    """Remove leading 'self' parameter from a method signature if present."""
    if fn.params and fn.params[0].name == "self":
        return FuncType(fn.params[1:], fn.ret, fn.type_params)
    return fn


def func_assignable(
    src: FuncType,
    dst: FuncType,
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
    check: AssignFn,
) -> bool:
    """Check function assignability: param counts (with defaults), contravariance, covariance."""
    if not check(src.ret, dst.ret, env, visited):
        return False
    src_req = sum(1 for p in src.params if not p.has_default)
    dst_req = sum(1 for p in dst.params if not p.has_default)
    if src_req > dst_req or len(src.params) < len(dst.params):
        return False
    return all(
        check(dp.type, sp.type, env, visited)
        for sp, dp in zip(src.params, dst.params, strict=False)
    )


def _collect_members(
    t: ClassType | InterfaceType,
    env: dict[str, TType],
    resolve: ResolveFn,
    seen: frozenset[str] = frozenset(),
    *,
    public_only: bool = False,
) -> tuple[dict[str, FieldSpec], dict[str, FuncType]]:
    """Collect attributes and methods, including inherited class members from env."""
    attrs: dict[str, FieldSpec] = {}
    methods: dict[str, FuncType] = {}
    if isinstance(t, ClassType) and t.name not in seen:
        next_seen = seen | {t.name}
        for base_name in t.bases:
            base = resolve(TypeRef(base_name), env)
            if isinstance(base, (ClassType, InterfaceType)):
                b_attrs, b_methods = _collect_members(
                    base, env, resolve, next_seen, public_only=public_only
                )
                attrs.update(b_attrs)
                methods.update(b_methods)
    priv_methods = t.private_methods if isinstance(t, ClassType) else frozenset()
    for attr in t.attrs:
        if public_only and attr.is_private:
            attrs.pop(attr.name, None)
        else:
            attrs[attr.name] = attr
    for m_name, m_fn in t.methods:
        if public_only and m_name in priv_methods:
            methods.pop(m_name, None)
        else:
            methods[m_name] = m_fn
    return attrs, methods


def interface_assignable(
    src: ClassType | InterfaceType,
    dst: InterfaceType,
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
    check: AssignFn,
    resolve: ResolveFn,
) -> bool:
    """Check structural conformance of a ClassType or InterfaceType to an InterfaceType."""
    src_attrs, src_methods = _collect_members(src, env, resolve, public_only=True)
    if not fields_assignable(tuple(src_attrs.values()), dst.attrs, env, visited, check):
        return False
    for m_name, dm_fn in dst.methods:
        sm_fn = src_methods.get(m_name)
        if sm_fn is None:
            return False
        if not func_assignable(_strip_self(sm_fn), _strip_self(dm_fn), env, visited, check):
            return False
    return True


def is_subclass(
    src: ClassType,
    dst: ClassType,
    env: dict[str, TType],
    resolve: ResolveFn,
    seen: frozenset[str] = frozenset(),
) -> bool:
    """Check nominal subclass relationship via bases."""
    if src == dst:
        return True
    if src.name in seen:
        return False
    next_seen = seen | {src.name}
    for base_name in src.bases:
        if base_name == dst.name:
            return True
        base = resolve(TypeRef(base_name), env)
        if isinstance(base, ClassType) and is_subclass(base, dst, env, resolve, next_seen):
            return True
    return False
