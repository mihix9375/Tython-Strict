"""Core AST statement node definitions for Tython."""

import ast
from dataclasses import dataclass
from typing import Literal

from tython.ctrl_nodes import (
    ForStmt,
    IfStmt,
    MatchCase,
    MatchStmt,
    Stmt,
    TryHandler,
    TryStmt,
    WhileStmt,
)
from tython.type_nodes import TypeNode


@dataclass(frozen=True, slots=True)
class ModuleNode:
    """Root AST node for a single .typy source file."""

    body: tuple[Stmt, ...]


@dataclass(frozen=True, slots=True)
class ImportStmt(Stmt):
    """Standard import statement."""

    names: tuple[tuple[str, str | None], ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class ImportFromStmt(Stmt):
    """Standard from ... import ... statement."""

    module: str
    names: tuple[tuple[str, str | None], ...]
    level: int
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class TypeAliasStmt(Stmt):
    """Type alias statement (type Name[T] = ...)."""

    name: str
    type_params: tuple[str, ...]
    value: TypeNode
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class VarDeclStmt(Stmt):
    """Variable declaration via const, let, or typed annotation."""

    kind: Literal["const", "let"]
    name: str
    type_ann: TypeNode | None
    value: ast.expr | None
    line: int
    col: int
    is_private: bool = False


@dataclass(frozen=True, slots=True)
class AssignStmt(Stmt):
    """Reassignment or attribute/subscript assignment."""

    target: ast.expr
    value: ast.expr
    op: str | None
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class ReturnStmt(Stmt):
    """Return statement."""

    value: ast.expr | None
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class RaiseStmt(Stmt):
    """Raise statement."""

    exc: ast.expr | None
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class ExprStmt(Stmt):
    """Standalone expression statement."""

    value: ast.expr
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class PassStmt(Stmt):
    """Pass statement."""

    line: int
    col: int


@dataclass(frozen=True, slots=True)
class BreakStmt(Stmt):
    """Break statement."""

    line: int
    col: int


@dataclass(frozen=True, slots=True)
class ContinueStmt(Stmt):
    """Continue statement."""

    line: int
    col: int


__all__ = [
    "AssignStmt",
    "BreakStmt",
    "ContinueStmt",
    "ExprStmt",
    "ForStmt",
    "IfStmt",
    "ImportFromStmt",
    "ImportStmt",
    "MatchCase",
    "MatchStmt",
    "ModuleNode",
    "PassStmt",
    "RaiseStmt",
    "ReturnStmt",
    "Stmt",
    "TryHandler",
    "TryStmt",
    "TypeAliasStmt",
    "VarDeclStmt",
    "WhileStmt",
]
