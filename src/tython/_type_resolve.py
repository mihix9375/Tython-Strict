"""Type-node resolution for Tython TypeNode ASTs."""

from tython._import_bind import resolve_module_type
from tython._type_subst import instantiate_generic
from tython.diagnostics import Diagnostic
from tython.type_nodes import (
    CallableTypeNode,
    DictShapeTypeNode,
    EllipsisTypeNode,
    LiteralTypeNode,
    NamedTypeNode,
    TypeNode,
    UnionTypeNode,
)
from tython.type_ops import make_union
from tython.typesys import (
    BOOL_TYPE,
    BYTES_TYPE,
    FLOAT_TYPE,
    INT_TYPE,
    NEVER_TYPE,
    NONE_TYPE,
    STR_TYPE,
    UNKNOWN_TYPE,
    DictType,
    FieldSpec,
    FuncType,
    ListType,
    LiteralType,
    ParamType,
    SetType,
    TType,
    TupleType,
    TypedDictShape,
    TypeRef,
    TypeVarType,
)

_PRIMITIVES: dict[str, TType] = {
    "int": INT_TYPE,
    "float": FLOAT_TYPE,
    "str": STR_TYPE,
    "bool": BOOL_TYPE,
    "bytes": BYTES_TYPE,
    "None": NONE_TYPE,
    "unknown": UNKNOWN_TYPE,
    "never": NEVER_TYPE,
    "Never": NEVER_TYPE,
    "typing.Never": NEVER_TYPE,
    "NoReturn": NEVER_TYPE,
    "typing.NoReturn": NEVER_TYPE,
}


def resolve_type_node(
    node: TypeNode,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    type_params: frozenset[str] = frozenset(),
    alias_name: str | None = None,
) -> TType:
    """Resolve a parsed TypeNode AST into a concrete static TType."""
    if isinstance(node, LiteralTypeNode):
        return LiteralType(node.value)
    if isinstance(node, EllipsisTypeNode):
        diagnostics.append(
            Diagnostic(filename, node.line, node.col, "TY102", "Unexpected '...' in type")
        )
        return UNKNOWN_TYPE
    if isinstance(node, UnionTypeNode):
        members = [
            resolve_type_node(m, type_env, diagnostics, filename, type_params)
            for m in node.members
        ]
        return make_union(*members)
    if isinstance(node, DictShapeTypeNode):
        fields = tuple(
            FieldSpec(
                f.key,
                resolve_type_node(f.type_node, type_env, diagnostics, filename, type_params),
                f.required,
            )
            for f in node.fields
        )
        return TypedDictShape(name=alias_name, fields=fields)
    if isinstance(node, CallableTypeNode):
        if len(node.params) == 1 and isinstance(node.params[0], EllipsisTypeNode):
            params: tuple[ParamType, ...] = (
                ParamType("*args", UNKNOWN_TYPE, has_default=True),
            )
        else:
            params = tuple(
                ParamType(
                    f"p{i}",
                    resolve_type_node(p, type_env, diagnostics, filename, type_params),
                )
                for i, p in enumerate(node.params)
            )
        ret = resolve_type_node(node.ret, type_env, diagnostics, filename, type_params)
        return FuncType(params=params, ret=ret)
    if isinstance(node, NamedTypeNode):
        return _resolve_named(node, type_env, diagnostics, filename, type_params)
    return UNKNOWN_TYPE


def _resolve_named(
    node: NamedTypeNode,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    type_params: frozenset[str],
) -> TType:
    """Resolve a NamedTypeNode (primitive, generic container, TypeVar, or named ref)."""
    name = node.name
    if name in type_params:
        if node.args:
            _err(diagnostics, filename, node, f"Type parameter {name!r} does not take arguments")
            return UNKNOWN_TYPE
        return TypeVarType(name)
    if name in _PRIMITIVES:
        if node.args:
            _err(diagnostics, filename, node, f"Type {name!r} does not accept type arguments")
        return _PRIMITIVES[name]
    if name in ("list", "typing.List", "set", "typing.Set"):
        if len(node.args) != 1:
            _err(diagnostics, filename, node, f"{name} requires exactly 1 type argument")
            return UNKNOWN_TYPE
        elem = resolve_type_node(node.args[0], type_env, diagnostics, filename, type_params)
        return ListType(elem) if name in ("list", "typing.List") else SetType(elem)
    if name in ("dict", "typing.Dict"):
        if len(node.args) != 2:
            _err(diagnostics, filename, node, f"{name} requires exactly 2 type arguments")
            return UNKNOWN_TYPE
        k = resolve_type_node(node.args[0], type_env, diagnostics, filename, type_params)
        v = resolve_type_node(node.args[1], type_env, diagnostics, filename, type_params)
        return DictType(k, v)
    if name in ("tuple", "typing.Tuple"):
        return _resolve_tuple(node, type_env, diagnostics, filename, type_params)
    if name in ("Union", "typing.Union"):
        if not node.args:
            _err(diagnostics, filename, node, "Union requires at least 1 type argument")
            return UNKNOWN_TYPE
        return make_union(
            *(resolve_type_node(a, type_env, diagnostics, filename, type_params) for a in node.args)
        )
    if name in ("Optional", "typing.Optional"):
        if len(node.args) != 1:
            _err(diagnostics, filename, node, "Optional requires exactly 1 type argument")
            return UNKNOWN_TYPE
        inner = resolve_type_node(node.args[0], type_env, diagnostics, filename, type_params)
        return make_union(inner, NONE_TYPE)
    if name in type_env:
        target = type_env[name]
        if isinstance(target, TypeRef):
            return target
        if node.args:
            resolved_args = tuple(
                resolve_type_node(a, type_env, diagnostics, filename, type_params)
                for a in node.args
            )
            return instantiate_generic(target, resolved_args, diagnostics, filename, node)
        return target
    if "." in name:
        mod_t = resolve_module_type(
            node, type_env, diagnostics, filename,
            lambda n: resolve_type_node(n, type_env, diagnostics, filename, type_params),
        )
        if mod_t is not None:
            return mod_t
    _err(diagnostics, filename, node, f"Unknown type {name!r}")
    return UNKNOWN_TYPE


def _resolve_tuple(
    node: NamedTypeNode,
    type_env: dict[str, TType],
    diagnostics: list[Diagnostic],
    filename: str,
    type_params: frozenset[str],
) -> TType:
    """Resolve tuple[...] into fixed or variadic TupleType."""
    if len(node.args) == 2 and isinstance(node.args[1], EllipsisTypeNode):
        elem = resolve_type_node(node.args[0], type_env, diagnostics, filename, type_params)
        return TupleType((elem,), variadic=True)
    if not node.args:
        return TupleType(())
    elems = tuple(
        resolve_type_node(a, type_env, diagnostics, filename, type_params) for a in node.args
    )
    return TupleType(elems, variadic=False)


def _err(diagnostics: list[Diagnostic], filename: str, node: NamedTypeNode, msg: str) -> None:
    """Append a TY102 diagnostic for a type resolution failure."""
    diagnostics.append(Diagnostic(filename, node.line, node.col, "TY102", msg))
