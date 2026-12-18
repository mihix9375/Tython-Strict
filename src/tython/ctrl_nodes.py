"""Base statement class and control-flow AST node definitions for Tython."""

import ast
from dataclasses import dataclass


class Stmt:
    """Base class for Tython statement nodes."""


@dataclass(frozen=True, slots=True)
class IfStmt(Stmt):
    """Conditional branch (elif is represented as nested IfStmt in orelse)."""

    test: ast.expr
    body: tuple[Stmt, ...]
    orelse: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class WhileStmt(Stmt):
    """While loop."""

    test: ast.expr
    body: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class ForStmt(Stmt):
    """For loop."""

    target: ast.expr
    iter_expr: ast.expr
    body: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class TryHandler:
    """Except handler inside a try statement."""

    exc_type: ast.expr | None
    name: str | None
    body: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class TryStmt(Stmt):
    """Try-except-finally statement."""

    body: tuple[Stmt, ...]
    handlers: tuple[TryHandler, ...]
    finalbody: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class MatchCase:
    """Case clause inside a match statement."""

    pattern: ast.pattern
    guard: ast.expr | None
    body: tuple[Stmt, ...]
    line: int
    col: int


@dataclass(frozen=True, slots=True)
class MatchStmt(Stmt):
    """Pattern-matching statement."""

    subject: ast.expr
    cases: tuple[MatchCase, ...]
    line: int
    col: int
