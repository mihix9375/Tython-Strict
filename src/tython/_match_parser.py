"""Parser for Tython match / case statements using CPython pattern parsing."""

import ast
import tokenize
from typing import Protocol

from tython.decl_parser import split_header_and_suite
from tython.nodes import MatchCase, MatchStmt, Stmt
from tython.parser_utils import find_top_level_op, parse_expr, slice_source, syntax_error

_ASSIGN_OPS = frozenset({
    "=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", ">>=", "<<=", "@=",
})


class MatchParser(Protocol):
    """Protocol for parser state required by match / case parsing."""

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

    def expect_indent(self) -> None:
        """Consume an INDENT token or raise TY001."""
        ...

    def consume_dedent(self) -> bool:
        """Consume a DEDENT token if present and return True."""
        ...

    def read_logical_line(self) -> list[tokenize.TokenInfo]:
        """Consume and return the next logical line's tokens."""
        ...

    def parse_suite(self, inline: list[tokenize.TokenInfo]) -> tuple[Stmt, ...]:
        """Parse an inline or indented statement suite."""
        ...


def is_match_header(line_toks: list[tokenize.TokenInfo]) -> bool:
    """Return True if line_toks is a 'match <subject>:' header rather than variable/assign."""
    if len(line_toks) < 3 or line_toks[0].string != "match":
        return False
    if line_toks[1].string == ":":
        return False
    colon_idx = find_top_level_op(line_toks, {":"})
    if colon_idx is None or colon_idx <= 1:
        return False
    return find_top_level_op(line_toks[:colon_idx], _ASSIGN_OPS) is None


def parse_match(
    parser: MatchParser, line_toks: list[tokenize.TokenInfo], line: int, col: int
) -> MatchStmt:
    """Parse 'match <subject>:' and its indented block of 'case' clauses."""
    hdr, inline = split_header_and_suite(line_toks, parser.filename)
    if len(hdr) < 2:
        syntax_error(parser.filename, line, col, "Expected subject expression in match statement")
    if inline:
        tok = inline[0]
        syntax_error(
            parser.filename, tok.start[0], tok.start[1] + 1,
            "match statement requires an indented block of case clauses",
        )
    subject = parse_expr(hdr[1:], parser.lines, parser.filename)
    parser.expect_indent()

    cases: list[MatchCase] = []
    while not parser.consume_dedent():
        if parser.at_end():
            syntax_error(parser.filename, line, col, "Unexpected end of match block")
        if parser.peek_token_str() != "case":
            bad_toks = parser.read_logical_line()
            tok = bad_toks[0]
            syntax_error(
                parser.filename, tok.start[0], tok.start[1] + 1,
                "Expected 'case' clause inside match block",
            )
        c_toks = parser.read_logical_line()
        c_line, c_col = c_toks[0].start[0], c_toks[0].start[1] + 1
        c_hdr, c_inline = split_header_and_suite(c_toks, parser.filename)
        if len(c_hdr) < 2:
            syntax_error(parser.filename, c_line, c_col, "Expected pattern in case clause")
        pattern, guard = _parse_case_header(c_hdr, parser.lines, parser.filename, c_line, c_col)
        c_body = parser.parse_suite(c_inline)
        cases.append(MatchCase(pattern, guard, c_body, c_line, c_col))

    if not cases:
        syntax_error(parser.filename, line, col, "Empty match block; expected at least one case")
    return MatchStmt(subject, tuple(cases), line, col)


def _parse_case_header(
    c_hdr: list[tokenize.TokenInfo],
    lines: list[str],
    filename: str,
    case_line: int,
    case_col: int,
) -> tuple[ast.pattern, ast.expr | None]:
    """Parse 'case <pattern> [if <guard>]' via CPython ast.parse and shift line numbers."""
    case_header = slice_source(lines, c_hdr[0].start, c_hdr[-1].end)
    snippet = f"match _:\n    {case_header}:\n        pass"
    try:
        mod = ast.parse(snippet, mode="exec")
    except SyntaxError as err:
        syntax_error(filename, case_line, case_col, err.msg)
    if (
        len(mod.body) != 1
        or not isinstance(mod.body[0], ast.Match)
        or len(mod.body[0].cases) != 1
    ):
        syntax_error(filename, case_line, case_col, "Invalid case clause header")
    mc = mod.body[0].cases[0]
    ast.increment_lineno(mc.pattern, case_line - 2)
    if mc.guard is not None:
        ast.increment_lineno(mc.guard, case_line - 2)
    return mc.pattern, mc.guard
