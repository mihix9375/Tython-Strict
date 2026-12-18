"""Lexical symbol table and binding result data structures for Tython."""

from dataclasses import dataclass, field
from typing import Literal

from tython.diagnostics import Diagnostic
from tython.typesys import TType

SymbolKind = Literal[
    "const", "let", "param", "func", "class", "interface", "type_alias", "import"
]

TYPING_SYMBOLS: frozenset[str] = frozenset({
    "Any", "Callable", "ClassVar", "Dict", "Final", "Generic", "Literal",
    "Never", "NoReturn", "Optional", "Protocol", "Self", "Set", "Tuple",
    "Type", "TypedDict", "TypeVar", "Union", "List",
})


@dataclass(frozen=True, slots=True)
class Symbol:
    """Represents a bound variable, function, class, interface, type alias, or import."""

    name: str
    type: TType
    kind: SymbolKind
    line: int
    col: int
    is_private: bool = False


@dataclass(slots=True)
class Scope:
    """Lexical symbol scope with optional parent chain."""

    parent: "Scope | None" = None
    symbols: dict[str, Symbol] = field(default_factory=dict)

    def define(self, symbol: Symbol) -> bool:
        """Register symbol in this scope; return False if already defined locally."""
        if symbol.name in self.symbols:
            return False
        self.symbols[symbol.name] = symbol
        return True

    def lookup(self, name: str) -> Symbol | None:
        """Look up name in this scope or enclosing parent scopes."""
        if name in self.symbols:
            return self.symbols[name]
        if self.parent is not None:
            return self.parent.lookup(name)
        return None

    def lookup_local(self, name: str) -> Symbol | None:
        """Look up name only in the current scope."""
        return self.symbols.get(name)


@dataclass(frozen=True, slots=True)
class BindResult:
    """Output of binding top-level module declarations."""

    scope: Scope
    type_env: dict[str, TType]
    diagnostics: tuple[Diagnostic, ...]
    private_names: frozenset[str] = frozenset()
