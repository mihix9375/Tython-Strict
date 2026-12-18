"""Generic type variable substitution and member collection helpers."""

from tython.diagnostics import Diagnostic
from tython.subtyping import resolve_type
from tython.type_nodes import NamedTypeNode
from tython.type_ops import make_union
from tython.typesys import (
    ClassType,
    DictType,
    FieldSpec,
    FuncType,
    InterfaceType,
    ListType,
    ParamType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    TypeRef,
    TypeVarType,
    UnionType,
)


def instantiate_generic(
    t: TType,
    args: tuple[TType, ...],
    diagnostics: list[Diagnostic],
    filename: str,
    node: NamedTypeNode,
) -> TType:
    """Substitute type arguments into a generic ClassType, InterfaceType, or type alias."""
    t_params = t.type_params if isinstance(t, (ClassType, InterfaceType)) else ()
    if not t_params:
        t_params = tuple(_collect_type_vars(t))
    if len(args) != len(t_params):
        msg = f"Type {node.name!r} expects {len(t_params)} type args, got {len(args)}"
        diagnostics.append(Diagnostic(filename, node.line, node.col, "TY102", msg))
        return t
    return substitute_type_vars(t, dict(zip(t_params, args, strict=True)))


def _collect_type_vars(t: TType, out: list[str] | None = None) -> list[str]:
    """Collect unique TypeVarType names in left-to-right traversal order."""
    acc = out if out is not None else []
    if isinstance(t, TypeVarType):
        if t.name not in acc:
            acc.append(t.name)
    elif isinstance(t, (ListType, SetType)):
        _collect_type_vars(t.elem, acc)
    elif isinstance(t, DictType):
        _collect_type_vars(t.key, acc)
        _collect_type_vars(t.value, acc)
    elif isinstance(t, (TupleType, UnionType)):
        items = t.elems if isinstance(t, TupleType) else t.members
        for e in items:
            _collect_type_vars(e, acc)
    elif isinstance(t, TypedDictShape):
        for f in t.fields:
            _collect_type_vars(f.type, acc)
    elif isinstance(t, FuncType):
        for p in t.params:
            _collect_type_vars(p.type, acc)
        _collect_type_vars(t.ret, acc)
    return acc


def substitute_type_vars(t: TType, mapping: dict[str, TType]) -> TType:
    """Recursively substitute TypeVarType occurrences using mapping."""
    if not mapping:
        return t
    if isinstance(t, TypeVarType):
        return mapping.get(t.name, t)
    if isinstance(t, ListType):
        return ListType(substitute_type_vars(t.elem, mapping))
    if isinstance(t, SetType):
        return SetType(substitute_type_vars(t.elem, mapping))
    if isinstance(t, DictType):
        return DictType(
            substitute_type_vars(t.key, mapping), substitute_type_vars(t.value, mapping)
        )
    if isinstance(t, TupleType):
        return TupleType(
            tuple(substitute_type_vars(e, mapping) for e in t.elems), variadic=t.variadic
        )
    if isinstance(t, UnionType):
        return make_union(*(substitute_type_vars(m, mapping) for m in t.members))
    if isinstance(t, TypedDictShape):
        fields = tuple(
            FieldSpec(f.name, substitute_type_vars(f.type, mapping), f.required)
            for f in t.fields
        )
        return TypedDictShape(t.name, fields)
    if isinstance(t, FuncType):
        return _subst_func(t, mapping)
    if isinstance(t, (ClassType, InterfaceType)):
        attrs = tuple(
            FieldSpec(
                a.name,
                substitute_type_vars(a.type, mapping),
                a.required,
                is_private=a.is_private,
            )
            for a in t.attrs
        )
        methods = tuple((n, _subst_func(fn, mapping)) for n, fn in t.methods)
        if isinstance(t, ClassType):
            return ClassType(
                t.name, attrs, methods, t.bases, (), private_methods=t.private_methods
            )
        return InterfaceType(t.name, attrs, methods, ())
    return t


def _subst_func(fn: FuncType, mapping: dict[str, TType]) -> FuncType:
    """Substitute type variables in a FuncType."""
    params = tuple(
        ParamType(p.name, substitute_type_vars(p.type, mapping), p.has_default)
        for p in fn.params
    )
    return FuncType(params, substitute_type_vars(fn.ret, mapping), fn.type_params)


def collect_class_members(
    t: ClassType | InterfaceType,
    env: dict[str, TType],
    seen: frozenset[str] = frozenset(),
) -> tuple[dict[str, FieldSpec], dict[str, FuncType]]:
    """Collect inherited and own attributes and methods of a ClassType or InterfaceType."""
    attrs: dict[str, FieldSpec] = {}
    methods: dict[str, FuncType] = {}
    if isinstance(t, ClassType) and t.name not in seen:
        next_seen = seen | {t.name}
        for base_name in t.bases:
            base = resolve_type(TypeRef(base_name), env)
            if isinstance(base, (ClassType, InterfaceType)):
                b_attrs, b_methods = collect_class_members(base, env, next_seen)
                attrs.update(b_attrs)
                methods.update(b_methods)
    for attr in t.attrs:
        attrs[attr.name] = attr
    for m_name, m_fn in t.methods:
        methods[m_name] = m_fn
    return attrs, methods


def find_private_owner(
    t: ClassType,
    attr: str,
    env: dict[str, TType],
    seen: frozenset[str] = frozenset(),
) -> str | None:
    """Return the owning class name if attr is private on t or an ancestor, else None."""
    if t.name in seen:
        return None
    for a in t.attrs:
        if a.name == attr:
            return t.name if a.is_private else None
    for m_name, _ in t.methods:
        if m_name == attr:
            return t.name if m_name in t.private_methods else None
    next_seen = seen | {t.name}
    for base_name in t.bases:
        base = resolve_type(TypeRef(base_name), env)
        if isinstance(base, ClassType):
            owner = find_private_owner(base, attr, env, next_seen)
            if owner is not None:
                return owner
    return None
