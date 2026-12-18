"""Resolution of function, interface, and class declaration ASTs for the binder."""

import ast

from tython._type_resolve import resolve_type_node
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef, ParamNode
from tython.diagnostics import Diagnostic
from tython.typesys import (
    NONE_TYPE,
    UNKNOWN_TYPE,
    ClassType,
    FieldSpec,
    FuncType,
    InterfaceType,
    ParamType,
    TType,
    TypeRef,
)


def resolve_params(
    params: tuple[ParamNode, ...],
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    type_params: frozenset[str],
    self_type: TType | None = None,
) -> tuple[ParamType, ...]:
    """Resolve parameter AST nodes into ParamType tuples."""
    resolved: list[ParamType] = []
    for idx, p in enumerate(params):
        if idx == 0 and self_type is not None and p.name in ("self", "cls") and p.type_ann is None:
            p_type = self_type
        elif p.type_ann is not None:
            p_type = resolve_type_node(p.type_ann, type_env, diagnostics, filename, type_params)
        else:
            p_type = UNKNOWN_TYPE
        resolved.append(ParamType(p.name, p_type, has_default=p.default is not None))
    return tuple(resolved)


def resolve_func_type(
    fn: FuncDef,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    self_type: TType | None = None,
    extra_type_params: frozenset[str] = frozenset(),
) -> FuncType:
    """Resolve a FuncDef signature into a FuncType."""
    tp = extra_type_params | frozenset(fn.type_params)
    params = resolve_params(fn.params, type_env, diagnostics, filename, tp, self_type)
    if fn.ret is not None:
        ret = resolve_type_node(fn.ret, type_env, diagnostics, filename, tp)
    elif self_type is not None and fn.name == "__init__":
        ret = NONE_TYPE
    else:
        ret = UNKNOWN_TYPE
    return FuncType(params=params, ret=ret, type_params=fn.type_params)


def resolve_interface(
    stmt: InterfaceDef,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
) -> InterfaceType:
    """Resolve an InterfaceDef AST node into an InterfaceType."""
    tp = frozenset(stmt.type_params)
    self_ref = TypeRef(stmt.name)
    attrs = tuple(
        FieldSpec(
            f.name,
            resolve_type_node(f.type_ann, type_env, diagnostics, filename, tp),
            not f.optional,
        )
        for f in stmt.fields
    )
    methods: list[tuple[str, FuncType]] = []
    for m in stmt.methods:
        params = resolve_params(m.params, type_env, diagnostics, filename, tp, self_ref)
        ret = (
            resolve_type_node(m.ret, type_env, diagnostics, filename, tp)
            if m.ret is not None
            else UNKNOWN_TYPE
        )
        methods.append((m.name, FuncType(params=params, ret=ret)))
    return InterfaceType(
        stmt.name, attrs=attrs, methods=tuple(methods), type_params=stmt.type_params
    )


def resolve_class(
    stmt: ClassDef,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
) -> ClassType:
    """Resolve a ClassDef AST node into a ClassType."""
    tp = frozenset(stmt.type_params)
    self_ref = TypeRef(stmt.name)
    attrs = tuple(
        FieldSpec(
            f.name,
            resolve_type_node(f.type_ann, type_env, diagnostics, filename, tp),
            not f.optional,
            is_private=f.is_private,
        )
        for f in stmt.fields
    )
    methods = tuple(
        (m.name, resolve_func_type(m, type_env, diagnostics, filename, self_ref, tp))
        for m in stmt.methods
    )
    private_methods = frozenset(m.name for m in stmt.methods if m.is_private)
    bases = tuple(b.id for b in stmt.bases if isinstance(b, ast.Name))
    return ClassType(
        stmt.name,
        attrs=attrs,
        methods=methods,
        bases=bases,
        type_params=stmt.type_params,
        private_methods=private_methods,
    )
