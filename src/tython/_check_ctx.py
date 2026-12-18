"""Shared mutable checking context passed between statement and expression checkers."""

import ast
from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from tython.binder import Scope
from tython.diagnostics import Diagnostic
from tython.narrowing import NarrowFacts, empty_facts
from tython.typesys import ParamType, TType

if TYPE_CHECKING:
    from tython.module_loader import ModuleLoader

_SENTINEL = object()


@dataclass(slots=True)
class CheckContext:
    """Carries lexical scope, narrowing facts, and output tables during checking."""

    filename: str
    scope: Scope
    type_env: dict[str, TType]
    diagnostics: list[Diagnostic] = field(default_factory=list)
    expr_types: dict[int, TType] = field(default_factory=dict)
    var_types: dict[int, TType] = field(default_factory=dict)
    facts: NarrowFacts = field(default_factory=empty_facts)
    ret_type: TType | None = None
    in_class: str | None = None
    dataclass_params: dict[str, tuple[ParamType, ...]] = field(default_factory=dict)
    exhausted_matches: set[int] = field(default_factory=set)
    loader: "ModuleLoader | None" = None

    def error(self, line: int, col: int, code: str, message: str) -> None:
        """Record a diagnostic at a 1-based line and column."""
        self.diagnostics.append(Diagnostic(self.filename, line, col, code, message))

    def expr_error(self, node: ast.AST, code: str, message: str) -> None:
        """Record a diagnostic at an ast expression's source position."""
        line = getattr(node, "lineno", 1)
        col = getattr(node, "col_offset", 0) + 1
        self.error(line, col, code, message)

    def lookup_var(self, name: str) -> TType | None:
        """Look up a variable's narrowed type or declared symbol type."""
        if name in self.facts.var_types:
            return self.facts.var_types[name]
        sym = self.scope.lookup(name)
        return sym.type if sym is not None else None

    def with_scope(self, scope: Scope, facts: NarrowFacts | None = None) -> "CheckContext":
        """Create a child context with a new scope and optional narrowing facts."""
        return CheckContext(
            filename=self.filename,
            scope=scope,
            type_env=self.type_env,
            diagnostics=self.diagnostics,
            expr_types=self.expr_types,
            var_types=self.var_types,
            facts=self.facts if facts is None else facts,
            ret_type=self.ret_type,
            in_class=self.in_class,
            dataclass_params=self.dataclass_params,
            exhausted_matches=self.exhausted_matches,
            loader=self.loader,
        )

    def with_facts(self, facts: NarrowFacts) -> "CheckContext":
        """Create a child context sharing the current scope with updated narrowing facts."""
        return self.with_scope(self.scope, facts=facts)

    def with_func(self, scope: Scope, ret_type: TType, in_class: str | None) -> "CheckContext":
        """Create a child context for checking a function or method body."""
        return CheckContext(
            filename=self.filename,
            scope=scope,
            type_env=self.type_env,
            diagnostics=self.diagnostics,
            expr_types=self.expr_types,
            var_types=self.var_types,
            facts=empty_facts(),
            ret_type=ret_type,
            in_class=in_class,
            dataclass_params=self.dataclass_params,
            exhausted_matches=set(),
            loader=self.loader,
        )
