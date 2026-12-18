"""Parsers for Tython type aliases, parameters, and function definitions."""

import ast
import tokenize
from typing import Protocol

from tython.decl_nodes import FuncDef, ParamNode
from tython.nodes import Stmt, TypeAliasStmt
from tython.parser_utils import (
    find_matching_bracket,
    find_top_level_op,
    is_valid_ident,
    parse_expr,
    parse_type_params,
    split_top_level,
    syntax_error,
)
from tython.type_parser import parse_type_tokens


class BlockParser(Protocol):
    """Protocol for parser callbacks required by declaration parsers."""

    filename: str
    lines: list[str]

    def parse_suite(self, inline: list[tokenize.TokenInfo]) -> tuple[Stmt, ...]:
        """Parse an inline or indented statement suite."""
        ...

    def expect_indent(self) -> None:
        """Consume an INDENT token or raise TY001."""
        ...

    def consume_dedent(self) -> bool:
        """Consume DEDENT if present and return True."""
        ...

    def peek_line(self) -> list[tokenize.TokenInfo]:
        """Peek at the next logical line's tokens without consuming them."""
        ...

    def read_logical_line(self) -> list[tokenize.TokenInfo]:
        """Consume and return the next logical line's tokens."""
        ...

    def parse_stmt(self) -> Stmt:
        """Parse a single statement (including decorators/compound statements)."""
        ...


def split_header_and_suite(
    line_tokens: list[tokenize.TokenInfo],
    filename: str,
) -> tuple[list[tokenize.TokenInfo], list[tokenize.TokenInfo]]:
    """Split a compound statement line at its top-level ':' into header and inline tokens."""
    colon_idx = find_top_level_op(line_tokens, {":"})
    if colon_idx is None:
        tok = line_tokens[-1]
        syntax_error(filename, tok.start[0], tok.start[1] + 1, "Expected ':'")
    return line_tokens[:colon_idx], line_tokens[colon_idx + 1 :]


def parse_opt_type_params(
    header: list[tokenize.TokenInfo],
    idx: int,
    filename: str,
) -> tuple[tuple[str, ...], int]:
    """Parse optional '[T, U]' type parameters starting at header[idx]."""
    if idx < len(header) and header[idx].string == "[":
        close_idx = find_matching_bracket(header, idx)
        if close_idx is None:
            tok = header[idx]
            syntax_error(filename, tok.start[0], tok.start[1] + 1, "Unclosed '['")
        return parse_type_params(header[idx + 1 : close_idx], filename), close_idx + 1
    return (), idx


def parse_type_alias(
    tokens: list[tokenize.TokenInfo],
    filename: str,
    line: int,
    col: int,
) -> TypeAliasStmt:
    """Parse 'type Name[T] = Type' into a TypeAliasStmt."""
    if len(tokens) < 4 or not is_valid_ident(tokens[1]):
        syntax_error(filename, line, col, "Invalid type alias declaration")
    name = tokens[1].string
    type_params, idx = parse_opt_type_params(tokens, 2, filename)
    if idx >= len(tokens) or tokens[idx].string != "=":
        syntax_error(filename, line, col, "Expected '=' in type alias")
    rhs = tokens[idx + 1 :]
    if not rhs:
        syntax_error(filename, line, col, "Expected type expression after '='")
    return TypeAliasStmt(name, type_params, parse_type_tokens(rhs, filename), line, col)


def parse_params(
    tokens: list[tokenize.TokenInfo],
    lines: list[str],
    filename: str,
) -> tuple[ParamNode, ...]:
    """Parse function or method parameter list inside '(...)'."""
    if not tokens:
        return ()
    groups = split_top_level(tokens, ",")
    if groups and not groups[-1]:
        groups.pop()
    params: list[ParamNode] = []
    for grp in groups:
        if not grp:
            syntax_error(filename, tokens[0].start[0], tokens[0].start[1] + 1, "Empty parameter")
        if len(grp) == 1 and grp[0].string in ("/", "*"):
            continue
        p_line, p_col = grp[0].start[0], grp[0].start[1] + 1
        pos = 1 if grp[0].string in ("*", "**") else 0
        prefix = grp[0].string if pos else ""
        if pos >= len(grp) or not is_valid_ident(grp[pos]):
            syntax_error(filename, p_line, p_col, "Expected parameter name")
        p_name = prefix + grp[pos].string
        rest = grp[pos + 1 :]
        eq_idx = find_top_level_op(rest, {"="})
        before_eq = rest if eq_idx is None else rest[:eq_idx]
        col_idx = find_top_level_op(before_eq, {":"})
        if (col_idx is not None and col_idx != 0) or (col_idx is None and before_eq):
            syntax_error(filename, p_line, p_col, f"Invalid parameter syntax near {p_name!r}")
        type_ann = None
        if col_idx is not None:
            if len(before_eq) < 2:
                syntax_error(filename, p_line, p_col, f"Missing type annotation for {p_name!r}")
            type_ann = parse_type_tokens(before_eq[1:], filename)
        default = None
        if eq_idx is not None:
            if eq_idx + 1 >= len(rest):
                syntax_error(filename, p_line, p_col, f"Missing default value for {p_name!r}")
            default = parse_expr(rest[eq_idx + 1 :], lines, filename)
        params.append(ParamNode(p_name, type_ann, default, p_line, p_col))
    return tuple(params)


def parse_func_def(
    parser: BlockParser,
    line_tokens: list[tokenize.TokenInfo],
    decorators: tuple[ast.expr, ...],
    is_async: bool,
    line: int,
    col: int,
) -> FuncDef:
    """Parse 'def name[T](...) -> Ret:' into a FuncDef."""
    header, inline = split_header_and_suite(line_tokens, parser.filename)
    if len(header) < 2 or not is_valid_ident(header[1]):
        syntax_error(parser.filename, line, col, "Expected function name")
    name = header[1].string
    type_params, idx = parse_opt_type_params(header, 2, parser.filename)
    if idx >= len(header) or header[idx].string != "(":
        syntax_error(parser.filename, line, col, "Expected '(' in function definition")
    close_p = find_matching_bracket(header, idx)
    if close_p is None:
        syntax_error(parser.filename, line, col, "Unclosed '(' in function parameters")
    params = parse_params(header[idx + 1 : close_p], parser.lines, parser.filename)
    idx = close_p + 1
    ret = None
    if idx < len(header):
        if header[idx].string != "->" or idx + 1 >= len(header):
            tok = header[idx]
            syntax_error(parser.filename, tok.start[0], tok.start[1] + 1, "Invalid return syntax")
        ret = parse_type_tokens(header[idx + 1 :], parser.filename)
    body = parser.parse_suite(inline)
    return FuncDef(name, type_params, params, ret, body, decorators, is_async, line, col)
