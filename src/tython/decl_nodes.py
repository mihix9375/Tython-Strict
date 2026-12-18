"""AST declaration statement nodes (functions, classes, interfaces)."""

import ast
from dataclasses import dataclass

from tython.nodes import Stmt
from tython.type_nodes import TypeNode


@dataclass(frozen=True, slots=True)
class ParamNode:
    """Function or method parameter AST node."""

    name: str
    type_ann: TypeNode | None
    default: ast.expr | None
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class InterfaceField:
    """Attribute declaration inside an interface or class."""

    name: str
    type_ann: TypeNode
    optional: bool
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class InterfaceMethod:
    """Method signature inside an interface."""

    name: str
    params: tuple[ParamNode, ...]
    ret: TypeNode | None
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class InterfaceDef(Stmt):
    """Structural interface block corresponding to typing.Protocol."""

    name: str
    type_params: tuple[str, ...]
    fields: tuple[InterfaceField, ...]
    methods: tuple[InterfaceMethod, ...]
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class FuncDef(Stmt):
    """Function or method definition."""

    name: str
    type_params: tuple[str, ...]
    params: tuple[ParamNode, ...]
    ret: TypeNode | None
    body: tuple[Stmt, ...]
    decorators: tuple[ast.expr, ...]
    is_async: bool
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class ClassDef(Stmt):
    """Nominal class definition."""

    name: str
    type_params: tuple[str, ...]
    bases: tuple[ast.expr, ...]
    fields: tuple[InterfaceField, ...]
    methods: tuple[FuncDef, ...]
    body: tuple[Stmt, ...]
    decorators: tuple[ast.expr, ...]
    line: int
    col: int
    is_private: bool = False
