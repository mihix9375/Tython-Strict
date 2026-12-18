"""Diagnostic data types and error formatting for Tython."""

from dataclasses import dataclass
from typing import Literal


@dataclass(frozen=True, slots=True)
class Diagnostic:
    """Represents a single static check or syntax diagnostic."""

    file: str
    line: int
    col: int
    code: str
    message: str
    severity: Literal["error", "warning"] = "error"

    def format(self) -> str:
        """Format diagnostic in compiler-standard file:line:col style."""
        return f"{self.file}:{self.line}:{self.col}: {self.severity}[{self.code}] {self.message}"


class TythonError(Exception):
    """Raised when parsing or type-checking fails with diagnostics."""

    def __init__(self, diagnostics: tuple[Diagnostic, ...]) -> None:
        self.diagnostics = diagnostics
        summary = "\n".join(d.format() for d in diagnostics)
        super().__init__(summary)
