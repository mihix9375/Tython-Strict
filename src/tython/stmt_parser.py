"""Parsers for Tython simple statements (declarations, imports, assignments, etc.)."""

import ast
import tokenize

from tython._vis_parser import split_visibility, with_private
from tython.ctrl_parser import CtrlParser
from tython.decl_parser import parse_type_alias
from tython.nodes import (
    AssignStmt,
    BreakStmt,
    ContinueStmt,
    ExprStmt,
    ImportFromStmt,
    ImportStmt,
    PassStmt,
    RaiseStmt,
    ReturnStmt,
    Stmt,
    VarDeclStmt,
)
from tython.parser_utils import (
    find_top_level_op,
    is_valid_ident,
    parse_expr,
    slice_source,
    syntax_error,
)
from tython.type_parser import parse_type_tokens

_ASSIGN_OPS = frozenset({
    "=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "&=", "|=", "^=", ">>=", "<<=", "@=",
})
_TARGET_NODES = (ast.Name, ast.Attribute, ast.Subscript, ast.Tuple, ast.List)
_AUG_TARGET_NODES = (ast.Name, ast.Attribute, ast.Subscript)


def parse_simple_stmt(parser: CtrlParser, line_toks: list[tokenize.TokenInfo]) -> Stmt:
    """Parse a single non-compound statement."""
    vis, toks = split_visibility(line_toks)
    is_priv = vis == "private"
    line, col = line_toks[0].start[0], line_toks[0].start[1] + 1
    kw = toks[0].string
    if kw in ("pass", "break", "continue"):
        if len(toks) != 1:
            syntax_error(parser.filename, line, col, f"Unexpected tokens after {kw!r}")
        cls = {"pass": PassStmt, "break": BreakStmt, "continue": ContinueStmt}[kw]
        return cls(line, col)
    if kw == "return":
        val = None if len(toks) == 1 else parse_expr(
            toks[1:], parser.lines, parser.filename
        )
        return ReturnStmt(val, line, col)
    if kw == "raise":
        exc = None if len(toks) == 1 else parse_expr(
            toks[1:], parser.lines, parser.filename
        )
        return RaiseStmt(exc, line, col)
    if kw in ("import", "from"):
        return _parse_import(parser, toks, line, col)
    if (
        kw == "type"
        and len(toks) >= 3
        and is_valid_ident(toks[1])
        and toks[2].string in ("=", "[")
    ):
        return with_private(parse_type_alias(toks, parser.filename, line, col), is_priv)
    if kw in ("const", "let"):
        return with_private(_parse_var_decl(parser, kw, toks, line, col), is_priv)
    if len(toks) >= 3 and is_valid_ident(toks[0]) and toks[1].string == ":":
        return with_private(_parse_typed_decl(parser, toks, line, col), is_priv)
    assign_idx = find_top_level_op(toks, _ASSIGN_OPS)
    if assign_idx is not None:
        op = toks[assign_idx].string
        if assign_idx == 0 or assign_idx + 1 >= len(toks):
            syntax_error(parser.filename, line, col, "Invalid assignment syntax")
        target = parse_expr(toks[:assign_idx], parser.lines, parser.filename)
        valid = _TARGET_NODES if op == "=" else _AUG_TARGET_NODES
        if not isinstance(target, valid):
            syntax_error(parser.filename, line, col, "Invalid assignment target")
        value = parse_expr(toks[assign_idx + 1 :], parser.lines, parser.filename)
        return AssignStmt(target, value, None if op == "=" else op, line, col)
    return ExprStmt(parse_expr(toks, parser.lines, parser.filename), line, col)


def _parse_import(
    parser: CtrlParser, toks: list[tokenize.TokenInfo], line: int, col: int
) -> Stmt:
    """Parse standard Python import / from-import statements."""
    text = slice_source(parser.lines, toks[0].start, toks[-1].end)
    try:
        mod = ast.parse(text, mode="exec")
    except SyntaxError as err:
        syntax_error(parser.filename, line, col, err.msg)
    if len(mod.body) != 1:
        syntax_error(parser.filename, line, col, "Invalid import statement")
    stmt = mod.body[0]
    if isinstance(stmt, ast.Import):
        return ImportStmt(tuple((a.name, a.asname) for a in stmt.names), line, col)
    if isinstance(stmt, ast.ImportFrom):
        names = tuple((a.name, a.asname) for a in stmt.names)
        return ImportFromStmt(stmt.module or "", names, stmt.level, line, col)
    syntax_error(parser.filename, line, col, "Invalid import statement")


def _parse_var_decl(
    parser: CtrlParser, kind: str, toks: list[tokenize.TokenInfo], line: int, col: int
) -> VarDeclStmt:
    """Parse 'const'/'let' variable declaration."""
    if len(toks) < 3 or not is_valid_ident(toks[1]):
        syntax_error(parser.filename, line, col, f"Invalid {kind} declaration")
    rest = toks[2:]
    eq_idx = find_top_level_op(rest, {"="})
    before_eq = rest if eq_idx is None else rest[:eq_idx]
    type_ann = None
    if before_eq:
        if before_eq[0].string != ":" or len(before_eq) < 2:
            syntax_error(parser.filename, line, col, f"Invalid type annotation in {kind}")
        type_ann = parse_type_tokens(before_eq[1:], parser.filename)
    value = None
    if eq_idx is not None:
        if eq_idx + 1 >= len(rest):
            syntax_error(parser.filename, line, col, f"Expected value after '=' in {kind}")
        value = parse_expr(rest[eq_idx + 1 :], parser.lines, parser.filename)
    if kind == "const" and value is None:
        syntax_error(parser.filename, line, col, "const declaration requires an initializer")
    if type_ann is None and value is None:
        syntax_error(parser.filename, line, col, "let declaration requires a type or initializer")
    return VarDeclStmt(kind, toks[1].string, type_ann, value, line, col)  # type: ignore[arg-type]


def _parse_typed_decl(
    parser: CtrlParser, toks: list[tokenize.TokenInfo], line: int, col: int
) -> VarDeclStmt:
    """Parse 'name: Type' or 'name: Type = expr' as VarDeclStmt(kind='let')."""
    rest = toks[2:]
    eq_idx = find_top_level_op(rest, {"="})
    ann_toks = rest if eq_idx is None else rest[:eq_idx]
    if not ann_toks:
        syntax_error(parser.filename, line, col, "Expected type annotation after ':'")
    type_ann = parse_type_tokens(ann_toks, parser.filename)
    value = None
    if eq_idx is not None:
        if eq_idx + 1 >= len(rest):
            syntax_error(parser.filename, line, col, "Expected value after '='")
        value = parse_expr(rest[eq_idx + 1 :], parser.lines, parser.filename)
    return VarDeclStmt("let", toks[0].string, type_ann, value, line, col)
