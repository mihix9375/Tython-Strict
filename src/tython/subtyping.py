"""Subtyping rules and type resolution for Tython."""

from tython._subtyping_struct import (
    fields_assignable,
    func_assignable,
    interface_assignable,
    is_subclass,
    tuple_assignable,
)
from tython.type_ops import make_union
from tython.typesys import (
    BOOL_TYPE,
    FLOAT_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    ClassType,
    DictType,
    FuncType,
    InterfaceType,
    ListType,
    LiteralType,
    NeverType,
    PrimitiveType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    TypeRef,
    TypeVarType,
    UnionType,
    UnknownType,
)


def resolve_type(
    t: TType,
    env: dict[str, TType],
    seen: frozenset[str] = frozenset(),
) -> TType:
    """Resolve TypeRef chains against env while guarding against recursive cycles."""
    if isinstance(t, TypeRef) and t.name in env and t.name not in seen:
        return resolve_type(env[t.name], env, seen | {t.name})
    return t


def narrow_none(t: TType, keep_none: bool) -> TType:
    """Remove or isolate NONE_TYPE from a type or UnionType."""
    if t == NONE_TYPE:
        return NONE_TYPE if keep_none else NEVER_TYPE
    if isinstance(t, UnionType):
        if keep_none:
            return NONE_TYPE if any(m == NONE_TYPE for m in t.members) else NEVER_TYPE
        return make_union(*(m for m in t.members if m != NONE_TYPE))
    if isinstance(t, UnknownType):
        return NONE_TYPE if keep_none else t
    return NEVER_TYPE if keep_none else t


def is_assignable(
    src: TType,
    dst: TType,
    env: dict[str, TType] | None = None,
    _visited: frozenset[tuple[int, int]] = frozenset(),
) -> bool:
    """Return True if src is assignable to dst under strict TypeScript-like rules."""
    env_map = env or {}
    src = resolve_type(src, env_map)
    dst = resolve_type(dst, env_map)
    if src is dst:
        return True
    pair = (id(src), id(dst))
    if pair in _visited:
        return True
    visited = _visited | {pair}

    if isinstance(src, NeverType) or isinstance(dst, UnknownType):
        return True
    if isinstance(src, UnionType):
        return all(is_assignable(m, dst, env_map, visited) for m in src.members)
    if isinstance(dst, UnionType):
        return any(is_assignable(src, m, env_map, visited) for m in dst.members)
    if isinstance(src, UnknownType):
        return False
    if isinstance(src, TypeRef) and isinstance(dst, TypeRef):
        return src.name == dst.name
    if isinstance(src, TypeVarType):
        if isinstance(dst, TypeVarType) and src.name == dst.name:
            return src.bound == dst.bound
        return src.bound is not None and is_assignable(src.bound, dst, env_map, visited)
    if isinstance(src, LiteralType):
        if isinstance(dst, LiteralType):
            return type(src.value) is type(dst.value) and src.value == dst.value
        return is_assignable(_literal_primitive(src.value), dst, env_map, visited)
    if isinstance(src, PrimitiveType) and isinstance(dst, PrimitiveType):
        return src.name == dst.name or (src == INT_TYPE and dst == FLOAT_TYPE)
    if isinstance(src, ListType) and isinstance(dst, ListType):
        return _mutable_container_assignable(src.elem, dst.elem, env_map, visited)
    if isinstance(src, SetType) and isinstance(dst, SetType):
        return _mutable_container_assignable(src.elem, dst.elem, env_map, visited)
    if isinstance(src, DictType) and isinstance(dst, DictType):
        s_k = resolve_type(src.key, env_map)
        s_v = resolve_type(src.value, env_map)
        if isinstance(s_k, NeverType) and isinstance(s_v, NeverType):
            return True
        return _invariant_equal(s_k, dst.key, env_map, visited) and _invariant_equal(
            s_v, dst.value, env_map, visited
        )
    if isinstance(src, TupleType) and isinstance(dst, TupleType):
        return tuple_assignable(src, dst, env_map, visited, is_assignable)
    if isinstance(src, TypedDictShape) and isinstance(dst, TypedDictShape):
        return fields_assignable(src.fields, dst.fields, env_map, visited, is_assignable)
    if isinstance(src, FuncType) and isinstance(dst, FuncType):
        return func_assignable(src, dst, env_map, visited, is_assignable)
    if isinstance(src, (ClassType, InterfaceType)) and isinstance(dst, InterfaceType):
        return interface_assignable(src, dst, env_map, visited, is_assignable, resolve_type)
    if isinstance(src, ClassType) and isinstance(dst, ClassType):
        return is_subclass(src, dst, env_map, resolve_type)
    return False


def _literal_primitive(value: int | str | bool) -> PrimitiveType:
    """Map a LiteralType value to its primitive type with strict bool/int separation."""
    if isinstance(value, bool):
        return BOOL_TYPE
    if isinstance(value, int):
        return INT_TYPE
    return STR_TYPE


def _invariant_equal(
    a: TType,
    b: TType,
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
) -> bool:
    """Check mutual assignability for invariant container type arguments."""
    return is_assignable(a, b, env, visited) and is_assignable(b, a, env, visited)


def _mutable_container_assignable(
    src_elem: TType,
    dst_elem: TType,
    env: dict[str, TType],
    visited: frozenset[tuple[int, int]],
) -> bool:
    """Check assignability for invariant list/set containers, allowing empty never containers."""
    resolved_src = resolve_type(src_elem, env)
    if isinstance(resolved_src, NeverType):
        return True
    return _invariant_equal(resolved_src, dst_elem, env, visited)
