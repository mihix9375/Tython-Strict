"""Parsers for Tython control-flow statements (if, while, for, try)."""

import ast
import tokenize
from typing import Protocol

from tython.decl_parser import split_header_and_suite
from tython.nodes import ForStmt, IfStmt, Stmt, TryHandler, TryStmt, WhileStmt
from tython.parser_utils import find_top_level_op, is_valid_ident, parse_expr, syntax_error

_TARGET_NODES = (ast.Name, ast.Attribute, ast.Subscript, ast.Tuple, ast.List)


class CtrlParser(Protocol):
    """Protocol for parser state required by control-flow parsers."""

    filename: str
    lines: list[str]

    def at_end(self) -> bool:
        """Return True if at ENDMARKER or past the token stream."""
        ...

    def at_dedent(self) -> bool:
        """Return True if the current token is DEDENT."""
        ...

    def peek_token_str(self) -> str:
        """Return the string of the current token, or empty string at EOF."""
        ...

    def read_logical_line(self) -> list[tokenize.TokenInfo]:
        """Consume and return the next logical line's tokens."""
        ...

    def parse_suite(self, inline: list[tokenize.TokenInfo]) -> tuple[Stmt, ...]:
        """Parse an inline or indented statement suite."""
        ...


def parse_if(
    parser: CtrlParser, line_toks: list[tokenize.TokenInfo], line: int, col: int
) -> IfStmt:
    """Parse if / elif / else into nested IfStmt nodes."""
    hdr, inline = split_header_and_suite(line_toks, parser.filename)
    if len(hdr) < 2:
        syntax_error(parser.filename, line, col, "Expected condition in if statement")
    test = parse_expr(hdr[1:], parser.lines, parser.filename)
    body = parser.parse_suite(inline)
    elifs: list[tuple[int, int, ast.expr, tuple[Stmt, ...]]] = []
    while not parser.at_end() and not parser.at_dedent() and parser.peek_token_str() == "elif":
        e_toks = parser.read_logical_line()
        e_line, e_col = e_toks[0].start[0], e_toks[0].start[1] + 1
        e_hdr, e_inl = split_header_and_suite(e_toks, parser.filename)
        if len(e_hdr) < 2:
            syntax_error(parser.filename, e_line, e_col, "Expected condition in elif")
        e_test = parse_expr(e_hdr[1:], parser.lines, parser.filename)
        elifs.append((e_line, e_col, e_test, parser.parse_suite(e_inl)))
    orelse: tuple[Stmt, ...] = ()
    if not parser.at_end() and not parser.at_dedent() and parser.peek_token_str() == "else":
        el_toks = parser.read_logical_line()
        el_hdr, el_inl = split_header_and_suite(el_toks, parser.filename)
        if len(el_hdr) != 1:
            tok = el_toks[0]
            syntax_error(parser.filename, tok.start[0], tok.start[1] + 1, "Invalid else syntax")
        orelse = parser.parse_suite(el_inl)
    for e_line, e_col, e_test, e_body in reversed(elifs):
        orelse = (IfStmt(e_test, e_body, orelse, e_line, e_col),)
    return IfStmt(test, body, orelse, line, col)


def parse_while(
    parser: CtrlParser, line_toks: list[tokenize.TokenInfo], line: int, col: int
) -> WhileStmt:
    """Parse 'while cond:'."""
    hdr, inline = split_header_and_suite(line_toks, parser.filename)
    if len(hdr) < 2:
        syntax_error(parser.filename, line, col, "Expected condition in while loop")
    test = parse_expr(hdr[1:], parser.lines, parser.filename)
    return WhileStmt(test, parser.parse_suite(inline), line, col)


def parse_for(
    parser: CtrlParser, line_toks: list[tokenize.TokenInfo], line: int, col: int
) -> ForStmt:
    """Parse 'for target in iter:'."""
    hdr, inline = split_header_and_suite(line_toks, parser.filename)
    clause = hdr[1:]
    in_idx = find_top_level_op(clause, {"in"})
    if in_idx is None or in_idx == 0 or in_idx + 1 >= len(clause):
        syntax_error(parser.filename, line, col, "Invalid for-loop header")
    target = parse_expr(clause[:in_idx], parser.lines, parser.filename)
    if not isinstance(target, _TARGET_NODES):
        syntax_error(parser.filename, line, col, "Invalid for-loop target")
    iter_expr = parse_expr(clause[in_idx + 1 :], parser.lines, parser.filename)
    return ForStmt(target, iter_expr, parser.parse_suite(inline), line, col)


def parse_try(
    parser: CtrlParser, line_toks: list[tokenize.TokenInfo], line: int, col: int
) -> TryStmt:
    """Parse try / except / finally."""
    hdr, inline = split_header_and_suite(line_toks, parser.filename)
    if len(hdr) != 1:
        syntax_error(parser.filename, line, col, "Invalid try header")
    body = parser.parse_suite(inline)
    handlers: list[TryHandler] = []
    while not parser.at_end() and not parser.at_dedent() and parser.peek_token_str() == "except":
        h_toks = parser.read_logical_line()
        h_line, h_col = h_toks[0].start[0], h_toks[0].start[1] + 1
        h_hdr, h_inl = split_header_and_suite(h_toks, parser.filename)
        clause = h_hdr[1:]
        exc_type, as_name = None, None
        if clause:
            as_idx = find_top_level_op(clause, {"as"})
            if as_idx is not None:
                if as_idx == 0 or as_idx + 1 != len(clause) - 1 or not is_valid_ident(clause[-1]):
                    syntax_error(parser.filename, h_line, h_col, "Invalid except 'as' clause")
                exc_type = parse_expr(clause[:as_idx], parser.lines, parser.filename)
                as_name = clause[-1].string
            else:
                exc_type = parse_expr(clause, parser.lines, parser.filename)
        handlers.append(TryHandler(exc_type, as_name, parser.parse_suite(h_inl), h_line, h_col))
    finalbody: tuple[Stmt, ...] = ()
    if not parser.at_end() and not parser.at_dedent() and parser.peek_token_str() == "finally":
        f_toks = parser.read_logical_line()
        f_hdr, f_inl = split_header_and_suite(f_toks, parser.filename)
        if len(f_hdr) != 1:
            tok = f_toks[0]
            syntax_error(parser.filename, tok.start[0], tok.start[1] + 1, "Invalid finally syntax")
        finalbody = parser.parse_suite(f_inl)
    if not handlers and not finalbody:
        syntax_error(parser.filename, line, col, "try block requires except or finally")
    return TryStmt(body, tuple(handlers), finalbody, line, col)
