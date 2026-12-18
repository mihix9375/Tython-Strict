"""Shared token, expression, and diagnostic utilities for the Tython parser."""

import ast
import io
import keyword
import tokenize
from collections.abc import Sequence
from typing import NoReturn

from tython.diagnostics import Diagnostic, TythonError

_OPENERS = frozenset({"(", "[", "{"})
_CLOSERS = frozenset({")", "]", "}"})
_SKIP_TOKENS = frozenset({tokenize.ENCODING, tokenize.COMMENT, tokenize.NL})


def syntax_error(filename: str, line: int, col: int, message: str) -> NoReturn:
    """Raise a TythonError with diagnostic code TY001."""
    raise TythonError((Diagnostic(filename, line, col, "TY001", message),))


def is_valid_ident(tok: tokenize.TokenInfo) -> bool:
    """Return True if tok is an identifier and not a hard Python keyword."""
    return tok.type == tokenize.NAME and not keyword.iskeyword(tok.string)


def tokenize_source(source: str, filename: str) -> tuple[list[str], list[tokenize.TokenInfo]]:
    """Tokenize source text, filtering comments/NL and converting lexer errors to TythonError."""
    lines = source.splitlines(keepends=True)
    tokens: list[tokenize.TokenInfo] = []
    try:
        for tok in tokenize.generate_tokens(io.StringIO(source).readline):
            if tok.type == tokenize.ERRORTOKEN:
                syntax_error(
                    filename, tok.start[0], tok.start[1] + 1, f"Unexpected token {tok.string!r}"
                )
            if tok.type not in _SKIP_TOKENS:
                tokens.append(tok)
    except IndentationError as err:
        syntax_error(filename, err.lineno or 1, err.offset or 1, err.msg or str(err))
    except tokenize.TokenError as err:
        msg = str(err.args[0]) if err.args else str(err)
        pos = err.args[1] if len(err.args) > 1 and isinstance(err.args[1], tuple) else (1, 0)
        syntax_error(filename, pos[0], pos[1] + 1, msg)
    return lines, tokens


def slice_source(lines: list[str], start: tuple[int, int], end: tuple[int, int]) -> str:
    """Extract the exact source substring between token start and end positions."""
    s_line, s_col = start
    e_line, e_col = end
    if s_line == e_line:
        return lines[s_line - 1][s_col:e_col]
    parts = [lines[s_line - 1][s_col:]]
    parts.extend(lines[s_line : e_line - 1])
    parts.append(lines[e_line - 1][:e_col])
    return "".join(parts)


def parse_expr(
    tokens: Sequence[tokenize.TokenInfo],
    lines: list[str],
    filename: str,
) -> ast.expr:
    """Parse a token slice as a Python expression with adjusted line numbers."""
    if not tokens:
        syntax_error(filename, 1, 1, "Expected expression")
    text = slice_source(lines, tokens[0].start, tokens[-1].end)
    base_line, base_col = tokens[0].start
    try:
        tree = ast.parse(text, mode="eval")
    except SyntaxError as err:
        err_line = base_line + (err.lineno or 1) - 1
        offset = err.offset or 1
        err_col = (base_col + offset) if (err.lineno or 1) == 1 else offset
        syntax_error(filename, err_line, err_col, err.msg)
    ast.increment_lineno(tree.body, base_line - 1)
    return tree.body


def find_top_level_op(
    tokens: Sequence[tokenize.TokenInfo],
    ops: set[str] | frozenset[str],
    start: int = 0,
) -> int | None:
    """Find the first index >= start at bracket depth 0 whose token string is in ops."""
    depth = 0
    for idx in range(start, len(tokens)):
        s = tokens[idx].string
        if s in _OPENERS:
            depth += 1
        elif s in _CLOSERS:
            depth = max(0, depth - 1)
        elif depth == 0 and s in ops:
            return idx
    return None


def find_matching_bracket(tokens: Sequence[tokenize.TokenInfo], open_idx: int) -> int | None:
    """Return the index of the closing bracket matching tokens[open_idx], or None."""
    depth = 0
    for idx in range(open_idx, len(tokens)):
        s = tokens[idx].string
        if s in _OPENERS:
            depth += 1
        elif s in _CLOSERS:
            depth -= 1
            if depth == 0:
                return idx
    return None


def split_top_level(
    tokens: Sequence[tokenize.TokenInfo],
    sep: str = ",",
) -> list[list[tokenize.TokenInfo]]:
    """Split tokens by sep at bracket depth 0."""
    groups: list[list[tokenize.TokenInfo]] = []
    cur: list[tokenize.TokenInfo] = []
    depth = 0
    for tok in tokens:
        s = tok.string
        if s in _OPENERS:
            depth += 1
            cur.append(tok)
        elif s in _CLOSERS:
            depth = max(0, depth - 1)
            cur.append(tok)
        elif depth == 0 and s == sep:
            groups.append(cur)
            cur = []
        else:
            cur.append(tok)
    groups.append(cur)
    return groups


def parse_type_params(tokens: Sequence[tokenize.TokenInfo], filename: str) -> tuple[str, ...]:
    """Parse generic type parameter names inside '[T, U]' (tokens without outer brackets)."""
    if not tokens:
        syntax_error(filename, 1, 1, "Empty generic type parameter list")
    parts = split_top_level(tokens, ",")
    if parts and not parts[-1]:
        parts.pop()
    names: list[str] = []
    for part in parts:
        if len(part) != 1 or not is_valid_ident(part[0]):
            tok = part[0] if part else tokens[0]
            syntax_error(filename, tok.start[0], tok.start[1] + 1, "Invalid type parameter name")
        names.append(part[0].string)
    if not names:
        syntax_error(filename, tokens[0].start[0], tokens[0].start[1] + 1, "Empty type parameters")
    return tuple(names)
