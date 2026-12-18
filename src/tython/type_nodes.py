"""AST nodes for Tython type annotations."""

from dataclasses import dataclass


class TypeNode:
    """Base class for parsed type-annotation syntax nodes."""


@dataclass(frozen=True, slots=True)
class NamedTypeNode(TypeNode):
    """Named type or generic application (e.g. int, list[str])."""

    name: str
    args: tuple[TypeNode, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class LiteralTypeNode(TypeNode):
    """Literal type value inside Literal[...] or standalone literal."""

    value: int | str | bool
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class UnionTypeNode(TypeNode):
    """Union syntax A | B."""

    members: tuple[TypeNode, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class DictShapeFieldNode:
    """Single field in an inline dict shape { "k"?: T }."""

    key: str
    type_node: TypeNode
    required: bool
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class DictShapeTypeNode(TypeNode):
    """Inline structural dictionary type { "id": int, "name"?: str }."""

    fields: tuple[DictShapeFieldNode, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class CallableTypeNode(TypeNode):
    """Callable[[Arg1, Arg2], Ret] type annotation."""

    params: tuple[TypeNode, ...]
    ret: TypeNode
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class EllipsisTypeNode(TypeNode):
    """Ellipsis '...' used inside tuple[T, ...]."""

    line: int
    col: int
