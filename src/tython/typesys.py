"""Static type system model for Tython."""

from dataclasses import dataclass
from typing import Literal


class TType:
    """Base class for all static Tython types."""


@dataclass(frozen=True, slots=True)
class PrimitiveType(TType):
    """Built-in primitive type (int, float, str, bool, bytes, None)."""

    name: Literal["int", "float", "str", "bool", "bytes", "None"]


@dataclass(frozen=True, slots=True)
class UnknownType(TType):
    """Safe top type requiring explicit narrowing before use."""


@dataclass(frozen=True, slots=True)
class NeverType(TType):
    """Bottom type representing unreachable or exhausted branches."""


@dataclass(frozen=True, slots=True)
class LiteralType(TType):
    """Singleton literal value type."""

    value: int | str | bool


@dataclass(frozen=True, slots=True)
class TypeVarType(TType):
    """Generic type parameter placeholder."""

    name: str
    bound: TType | None = None


@dataclass(frozen=True, slots=True)
class TypeRef(TType):
    """Named reference for recursive or forward-declared types."""

    name: str


@dataclass(frozen=True, slots=True)
class ListType(TType):
    """Homogeneous mutable list type."""

    elem: TType


@dataclass(frozen=True, slots=True)
class SetType(TType):
    """Homogeneous mutable set type."""

    elem: TType


@dataclass(frozen=True, slots=True)
class DictType(TType):
    """Homogeneous key-value mapping type."""

    key: TType
    value: TType


@dataclass(frozen=True, slots=True)
class TupleType(TType):
    """Fixed or variadic tuple type."""

    elems: tuple[TType, ...]
    variadic: bool = False


@dataclass(frozen=True, slots=True)
class UnionType(TType):
    """Normalized union of multiple distinct types."""

    members: tuple[TType, ...]


@dataclass(frozen=True, slots=True)
class FieldSpec:
    """Field or property entry on a dict shape, interface, or class."""

    name: str
    type: TType
    required: bool = True
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class TypedDictShape(TType):
    """Structural dictionary shape corresponding to TypedDict."""

    name: str | None
    fields: tuple[FieldSpec, ...]


@dataclass(frozen=True, slots=True)
class ParamType:
    """Function parameter signature element."""

    name: str
    type: TType
    has_default: bool = False


@dataclass(frozen=True, slots=True)
class FuncType(TType):
    """Callable signature with optional generic type parameters."""

    params: tuple[ParamType, ...]
    ret: TType
    type_params: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class InterfaceType(TType):
    """Structural object interface corresponding to typing.Protocol."""

    name: str
    attrs: tuple[FieldSpec, ...]
    methods: tuple[tuple[str, FuncType], ...]
    type_params: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class ClassType(TType):
    """Nominal class type with attributes and methods."""

    name: str
    attrs: tuple[FieldSpec, ...]
    methods: tuple[tuple[str, FuncType], ...]
    bases: tuple[str, ...] = ()
    type_params: tuple[str, ...] = ()
    private_methods: frozenset[str] = frozenset()


@dataclass(frozen=True, slots=True)
class ModuleType(TType):
    """Imported module namespace exposing public symbols and types."""

    name: str
    members: tuple[tuple[str, TType], ...]
    types: tuple[tuple[str, TType], ...] = ()
    private_names: frozenset[str] = frozenset()


INT_TYPE = PrimitiveType("int")
FLOAT_TYPE = PrimitiveType("float")
STR_TYPE = PrimitiveType("str")
BOOL_TYPE = PrimitiveType("bool")
BYTES_TYPE = PrimitiveType("bytes")
NONE_TYPE = PrimitiveType("None")
UNKNOWN_TYPE = UnknownType()
NEVER_TYPE = NeverType()
