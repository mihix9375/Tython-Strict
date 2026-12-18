"""Document analysis, diagnostics conversion, hover, and completion for Tython LSP."""

import ast

from tython.binder import Symbol
from tython.checker import CheckResult, check_source
from tython.diagnostics import Diagnostic
from tython.lsp._hover import decl_label, innermost_expr
from tython.lsp.protocol import uri_to_path
from tython.type_ops import format_type
from tython.typesys import ClassType, FuncType, InterfaceType, TType

_BUILTIN_TYPES: tuple[str, ...] = (
    "int", "float", "str", "bool", "bytes", "None", "unknown", "never",
)
_KEYWORDS: tuple[str, ...] = (
    "const", "let", "interface", "type", "private", "public",
    "match", "case", "def", "class", "if", "elif", "else", "return",
)
_KIND_MAP: dict[str, int] = {
    "func": 3, "let": 6, "param": 6, "class": 7,
    "type_alias": 7, "interface": 8, "import": 9, "const": 21,
}


def diagnostic_to_lsp(diag: Diagnostic) -> dict[str, object]:
    """Convert a 1-based Tython Diagnostic into an LSP Diagnostic dictionary."""
    line_0 = max(diag.line - 1, 0)
    col_0 = max(diag.col - 1, 0)
    return {
        "range": {
            "start": {"line": line_0, "character": col_0},
            "end": {"line": line_0, "character": col_0 + 1},
        },
        "severity": 1 if diag.severity == "error" else 2,
        "code": diag.code,
        "source": "tython",
        "message": diag.message,
    }


def analyze_document(uri: str, text: str) -> tuple[CheckResult, list[dict[str, object]]]:
    """Type-check document text and return (CheckResult, LSP diagnostic list)."""
    result = check_source(text, uri_to_path(uri))
    return result, [diagnostic_to_lsp(d) for d in result.diagnostics]


def _format_func(name: str, fn: FuncType) -> str:
    """Format a FuncType with its function name."""
    params = ", ".join(f"{p.name}: {format_type(p.type)}" for p in fn.params)
    return f"def {name}({params}) -> {format_type(fn.ret)}"


def _format_symbol(sym: Symbol) -> str:
    """Format a bound Symbol into a concise Tython hover label."""
    if sym.kind == "func" and isinstance(sym.type, FuncType):
        return _format_func(sym.name, sym.type)
    if sym.kind in ("const", "let", "param"):
        return f"({sym.kind}) {sym.name}: {format_type(sym.type)}"
    if sym.kind == "type_alias":
        return f"type {sym.name} = {format_type(sym.type)}"
    if sym.kind in ("class", "interface"):
        return f"{sym.kind} {sym.name}"
    return f"{sym.name}: {format_type(sym.type)}"


def _word_at(text: str, line: int, character: int) -> str:
    """Extract identifier surrounding 0-based (line, character), or empty string."""
    lines = text.splitlines()
    if line < 0 or line >= len(lines):
        return ""
    src = lines[line]
    if character < 0 or character >= len(src):
        return ""
    if not (src[character].isalnum() or src[character] == "_"):
        return ""
    start = character
    while start > 0 and (src[start - 1].isalnum() or src[start - 1] == "_"):
        start -= 1
    end = character + 1
    while end < len(src) and (src[end].isalnum() or src[end] == "_"):
        end += 1
    return src[start:end]


def _expr_label(result: CheckResult, expr: ast.expr) -> str:
    """Format a typed ast.expr into a concise hover label."""
    expr_t: TType = result.expr_types[id(expr)]
    if isinstance(expr, ast.Name):
        sym = result.symbols.get(expr.id)
        if sym is not None and sym.kind == "func" and isinstance(sym.type, FuncType):
            return _format_func(expr.id, sym.type)
        if sym is not None and sym.kind in ("const", "let", "param"):
            return f"({sym.kind}) {expr.id}: {format_type(expr_t)}"
        return f"{expr.id}: {format_type(expr_t)}"
    return format_type(expr_t)


def hover_at(result: CheckResult, text: str, line: int, character: int) -> dict[str, object] | None:
    """Compute an LSP Hover payload at 0-based (line, character), or None."""
    lineno = line + 1
    word = _word_at(text, line, character)
    label = decl_label(result, word, lineno, _format_func, _format_symbol)
    if label is None and (expr := innermost_expr(result, text, lineno, character)) is not None:
        label = _expr_label(result, expr)
    if label is None and word:
        if (sym := result.symbols.get(word)) is not None:
            label = _format_symbol(sym)
        elif (tv := result.type_env.get(word)) is not None:
            label = f"type {word} = {format_type(tv)}"
    if label is None:
        return None
    return {"contents": {"kind": "markdown", "value": f"```tython\n{label}\n```"}}


def completions_for(result: CheckResult | None) -> list[dict[str, object]]:
    """Build LSP CompletionItem list from symbols, types, built-ins, and keywords."""
    items: list[dict[str, object]] = []
    seen: set[str] = set()
    if result is not None:
        for name, sym in result.symbols.items():
            seen.add(name)
            items.append({
                "label": name,
                "kind": _KIND_MAP.get(sym.kind, 6),
                "detail": format_type(sym.type),
            })
        for name, t in result.type_env.items():
            if name not in seen:
                seen.add(name)
                kind = (
                    8 if isinstance(t, InterfaceType)
                    else (7 if isinstance(t, ClassType) else 25)
                )
                items.append({"label": name, "kind": kind, "detail": format_type(t)})
    for tname in _BUILTIN_TYPES:
        if tname not in seen:
            seen.add(tname)
            items.append({"label": tname, "kind": 7, "detail": "builtin type"})
    for kw in _KEYWORDS:
        if kw not in seen:
            seen.add(kw)
            items.append({"label": kw, "kind": 14, "detail": "keyword"})
    return items
