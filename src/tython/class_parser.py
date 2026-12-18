"""Parsers for Tython interface and class definitions."""

import ast
import tokenize

from tython._vis_parser import split_visibility
from tython.decl_nodes import (
    ClassDef,
    FuncDef,
    InterfaceDef,
    InterfaceField,
    InterfaceMethod,
)
from tython.decl_parser import (
    BlockParser,
    parse_func_def,
    parse_opt_type_params,
    split_header_and_suite,
)
from tython.nodes import ExprStmt, PassStmt, Stmt, VarDeclStmt
from tython.parser_utils import (
    find_matching_bracket,
    is_valid_ident,
    parse_expr,
    split_top_level,
    syntax_error,
)
from tython.type_parser import parse_type_tokens


def _is_valid_interface_body(body: tuple[Stmt, ...]) -> bool:
    """Return True if an interface method body contains only 'pass', '...', or docstrings."""
    if not body:
        return False
    for stmt in body:
        if isinstance(stmt, PassStmt):
            continue
        if (
            isinstance(stmt, ExprStmt)
            and isinstance(stmt.value, ast.Constant)
            and (stmt.value.value is Ellipsis or isinstance(stmt.value.value, str))
        ):
            continue
        return False
    return True


def _parse_interface_field(
    toks: list[tokenize.TokenInfo], filename: str, *, is_private: bool = False
) -> InterfaceField:
    """Parse 'field: Type' or 'field?: Type' inside an interface or class."""
    f_line, f_col = toks[0].start[0], toks[0].start[1] + 1
    if not is_valid_ident(toks[0]):
        syntax_error(filename, f_line, f_col, "Expected field name")
    optional = len(toks) >= 2 and toks[1].string == "?"
    colon_pos = 2 if optional else 1
    if len(toks) <= colon_pos + 1 or toks[colon_pos].string != ":":
        syntax_error(filename, f_line, f_col, "Expected ':' and type annotation for field")
    t_node = parse_type_tokens(toks[colon_pos + 1 :], filename)
    return InterfaceField(toks[0].string, t_node, optional, f_line, f_col, is_private=is_private)


def parse_interface(
    parser: BlockParser,
    line_tokens: list[tokenize.TokenInfo],
    line: int,
    col: int,
) -> InterfaceDef:
    """Parse 'interface Name[T]:' into an InterfaceDef."""
    header, inline = split_header_and_suite(line_tokens, parser.filename)
    if len(header) < 2 or not is_valid_ident(header[1]):
        syntax_error(parser.filename, line, col, "Expected interface name")
    name = header[1].string
    type_params, idx = parse_opt_type_params(header, 2, parser.filename)
    if idx != len(header):
        tok = header[idx]
        syntax_error(parser.filename, tok.start[0], tok.start[1] + 1, "Unexpected token in header")
    if inline:
        if len(inline) != 1 or inline[0].string != "pass":
            syntax_error(parser.filename, line, col, "Inline interface body only supports 'pass'")
        return InterfaceDef(name, type_params, (), (), line, col)
    fields: list[InterfaceField] = []
    methods: list[InterfaceMethod] = []
    parser.expect_indent()
    while not parser.consume_dedent():
        toks = parser.read_logical_line()
        vis, rest = split_visibility(toks)
        if vis == "private":
            syntax_error(
                parser.filename, toks[0].start[0], toks[0].start[1] + 1,
                "Interface members cannot be private",
            )
        if rest[0].string == "pass" and len(rest) == 1:
            continue
        if rest[0].string == "def":
            fn = parse_func_def(
                parser, rest, (), False, rest[0].start[0], rest[0].start[1] + 1
            )
            if not _is_valid_interface_body(fn.body):
                syntax_error(
                    parser.filename, fn.line, fn.col, "Interface methods must use '...' or 'pass'"
                )
            methods.append(InterfaceMethod(fn.name, fn.params, fn.ret, fn.line, fn.col))
        else:
            fields.append(_parse_interface_field(rest, parser.filename))
    return InterfaceDef(name, type_params, tuple(fields), tuple(methods), line, col)


def parse_class_def(
    parser: BlockParser,
    line_tokens: list[tokenize.TokenInfo],
    decorators: tuple[ast.expr, ...],
    line: int,
    col: int,
) -> ClassDef:
    """Parse 'class Name[T](Bases):' into a ClassDef."""
    header, inline = split_header_and_suite(line_tokens, parser.filename)
    if len(header) < 2 or not is_valid_ident(header[1]):
        syntax_error(parser.filename, line, col, "Expected class name")
    name = header[1].string
    type_params, idx = parse_opt_type_params(header, 2, parser.filename)
    bases: list[ast.expr] = []
    if idx < len(header) and header[idx].string == "(":
        close_p = find_matching_bracket(header, idx)
        if close_p is None:
            syntax_error(parser.filename, line, col, "Unclosed '(' in class bases")
        groups = split_top_level(header[idx + 1 : close_p], ",")
        if groups and not groups[-1]:
            groups.pop()
        for grp in groups:
            if not grp:
                syntax_error(parser.filename, line, col, "Empty base class expression")
            bases.append(parse_expr(grp, parser.lines, parser.filename))
        idx = close_p + 1
    if idx != len(header):
        tok = header[idx]
        syntax_error(
            parser.filename, tok.start[0], tok.start[1] + 1, "Unexpected token in class header"
        )
    fields: list[InterfaceField] = []
    methods: list[FuncDef] = []
    body: list[Stmt] = []
    if inline:
        body.extend(parser.parse_suite(inline))
        for stmt in body:
            if isinstance(stmt, VarDeclStmt) and stmt.type_ann is not None:
                fields.append(
                    InterfaceField(
                        stmt.name, stmt.type_ann, False, stmt.line, stmt.col,
                        is_private=stmt.is_private,
                    )
                )
    else:
        parser.expect_indent()
        while not parser.consume_dedent():
            toks = parser.peek_line()
            vis, rest = split_visibility(toks)
            if len(rest) >= 3 and is_valid_ident(rest[0]) and rest[1].string == "?":
                parser.read_logical_line()
                fields.append(
                    _parse_interface_field(rest, parser.filename, is_private=(vis == "private"))
                )
                continue
            stmt = parser.parse_stmt()
            body.append(stmt)
            if isinstance(stmt, FuncDef):
                methods.append(stmt)
            elif isinstance(stmt, VarDeclStmt) and stmt.type_ann is not None:
                fields.append(
                    InterfaceField(
                        stmt.name, stmt.type_ann, False, stmt.line, stmt.col,
                        is_private=stmt.is_private,
                    )
                )
    return ClassDef(
        name,
        type_params,
        tuple(bases),
        tuple(fields),
        tuple(methods),
        tuple(body),
        decorators,
        line,
        col,
    )
