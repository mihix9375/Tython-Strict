"""AST statement and expression span lookup helpers for Tython LSP hover."""

import ast
import io
import tokenize
from collections.abc import Iterator

from tython.binder import Symbol
from tython.checker import CheckResult
from tython.ctrl_nodes import ForStmt, IfStmt, MatchStmt, Stmt, TryStmt, WhileStmt
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.nodes import (
    AssignStmt,
    ExprStmt,
    RaiseStmt,
    ReturnStmt,
    TypeAliasStmt,
    VarDeclStmt,
)
from tython.type_ops import format_type
from tython.typesys import FuncType


def _iter_stmts(stmts: tuple[Stmt, ...]) -> Iterator[Stmt]:
    """Yield statements recursively across declarations and control-flow blocks."""
    for s in stmts:
        yield s
        if isinstance(s, (FuncDef, ClassDef, WhileStmt, ForStmt)):
            yield from _iter_stmts(s.body)
        elif isinstance(s, IfStmt):
            yield from _iter_stmts(s.body)
            yield from _iter_stmts(s.orelse)
        elif isinstance(s, TryStmt):
            yield from _iter_stmts(s.body)
            for h in s.handlers:
                yield from _iter_stmts(h.body)
            yield from _iter_stmts(s.finalbody)
        elif isinstance(s, MatchStmt):
            for c in s.cases:
                yield from _iter_stmts(c.body)


def _after_token(line_str: str, target: str) -> int:
    """Return 0-based column of the token immediately following target at depth 0."""
    stripped = line_str.lstrip()
    indent = len(line_str) - len(stripped)
    depth = 0
    found = False
    try:
        for tok in tokenize.generate_tokens(io.StringIO(stripped).readline):
            if tok.type in (tokenize.ENCODING, tokenize.NL, tokenize.NEWLINE):
                continue
            if found:
                return indent + tok.start[1]
            if tok.string in ("(", "[", "{"):
                depth += 1
            elif tok.string in (")", "]", "}"):
                depth = max(0, depth - 1)
            elif depth == 0 and tok.string == target:
                found = True
    except tokenize.TokenError:
        pass
    return indent


def _iter_expr_roots(stmt: Stmt, lines: list[str]) -> Iterator[tuple[ast.expr, int]]:
    """Yield (expr_root, first_line_base_col) pairs attached to a Tython statement."""
    def line_of(node: ast.expr) -> str:
        ln = getattr(node, "lineno", 1)
        return lines[ln - 1] if 1 <= ln <= len(lines) else ""

    if isinstance(stmt, VarDeclStmt) and stmt.value is not None:
        yield stmt.value, _after_token(line_of(stmt.value), "=")
    elif isinstance(stmt, AssignStmt):
        yield stmt.target, stmt.col - 1
        yield stmt.value, _after_token(line_of(stmt.value), stmt.op or "=")
    elif isinstance(stmt, ReturnStmt) and stmt.value is not None:
        yield stmt.value, _after_token(line_of(stmt.value), "return")
    elif isinstance(stmt, RaiseStmt) and stmt.exc is not None:
        yield stmt.exc, _after_token(line_of(stmt.exc), "raise")
    elif isinstance(stmt, ExprStmt):
        yield stmt.value, stmt.col - 1
    elif isinstance(stmt, IfStmt):
        s_line = line_of(stmt.test)
        kw = "elif" if s_line.lstrip().startswith("elif") else "if"
        yield stmt.test, _after_token(s_line, kw)
    elif isinstance(stmt, WhileStmt):
        yield stmt.test, _after_token(line_of(stmt.test), "while")
    elif isinstance(stmt, ForStmt):
        yield stmt.target, _after_token(line_of(stmt.target), "for")
        yield stmt.iter_expr, _after_token(line_of(stmt.iter_expr), "in")
    elif isinstance(stmt, MatchStmt):
        yield stmt.subject, _after_token(line_of(stmt.subject), "match")
        for c in stmt.cases:
            if c.guard is not None:
                yield c.guard, _after_token(line_of(c.guard), "if")
    elif isinstance(stmt, FuncDef):
        for d in stmt.decorators:
            yield d, _after_token(line_of(d), "@")
        for p in stmt.params:
            if p.default is not None:
                yield p.default, _after_token(line_of(p.default), "=")
    elif isinstance(stmt, ClassDef):
        for d in stmt.decorators:
            yield d, _after_token(line_of(d), "@")


def decl_label(
    result: CheckResult,
    word: str,
    lineno: int,
    format_func_fn: object,
    format_symbol_fn: object,
) -> str | None:
    """Return hover label if (word, lineno) matches a declaration header."""
    if not word or not callable(format_func_fn) or not callable(format_symbol_fn):
        return None
    for stmt in _iter_stmts(result.module.body):
        if isinstance(stmt, VarDeclStmt) and stmt.line == lineno and stmt.name == word:
            if (vt := result.var_types.get(id(stmt))) is not None:
                return f"({stmt.kind}) {stmt.name}: {format_type(vt)}"
        elif isinstance(stmt, FuncDef):
            sym = result.symbols.get(stmt.name)
            fn_t = sym.type if sym is not None and isinstance(sym.type, FuncType) else None
            if stmt.line == lineno and stmt.name == word and fn_t is not None:
                return str(format_func_fn(stmt.name, fn_t))
            for idx, p in enumerate(stmt.params):
                if (
                    p.line == lineno
                    and p.name == word
                    and fn_t is not None
                    and idx < len(fn_t.params)
                ):
                    return f"(param) {p.name}: {format_type(fn_t.params[idx].type)}"
        elif (
            isinstance(stmt, (ClassDef, InterfaceDef, TypeAliasStmt))
            and stmt.line == lineno
            and stmt.name == word
            and (s := result.symbols.get(word)) is not None
        ):
            assert isinstance(s, Symbol)
            return str(format_symbol_fn(s))
    return None


def innermost_expr(result: CheckResult, text: str, lineno: int, col: int) -> ast.expr | None:
    """Find the smallest typed ast.expr covering 1-based lineno and 0-based col."""
    lines = text.splitlines()
    best: ast.expr | None = None
    best_span: tuple[int, int] | None = None
    for stmt in _iter_stmts(result.module.body):
        for root, base_col in _iter_expr_roots(stmt, lines):
            root_line = getattr(root, "lineno", None)
            for node in ast.walk(root):
                if not isinstance(node, ast.expr) or id(node) not in result.expr_types:
                    continue
                s_l = getattr(node, "lineno", None)
                s_c = getattr(node, "col_offset", None)
                e_l = getattr(node, "end_lineno", None)
                e_c = getattr(node, "end_col_offset", None)
                if s_l is None or s_c is None or e_l is None or e_c is None:
                    continue
                adj_s = s_c + (base_col if s_l == root_line else 0)
                adj_e = e_c + (base_col if e_l == root_line else 0)
                if (s_l, adj_s) <= (lineno, col) < (e_l, adj_e):
                    span = (e_l - s_l, adj_e - adj_s)
                    if best_span is None or span < best_span:
                        best, best_span = node, span
    return best
