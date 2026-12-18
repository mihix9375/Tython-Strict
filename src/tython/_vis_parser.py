"""Soft visibility modifier ('private' / 'public') helpers for the Tython parser."""

import tokenize
from dataclasses import replace

from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.nodes import Stmt, TypeAliasStmt, VarDeclStmt
from tython.parser_utils import is_valid_ident


def is_declarable_start(tokens: list[tokenize.TokenInfo]) -> bool:
    """Return True if tokens begin a construct that accepts 'private'/'public' modifiers."""
    if not tokens:
        return False
    first = tokens[0].string
    if first in ("const", "let", "def", "class"):
        return True
    if first == "async" and len(tokens) >= 2 and tokens[1].string == "def":
        return True
    if first == "interface" and len(tokens) >= 2 and is_valid_ident(tokens[1]):
        return True
    if (
        first == "type"
        and len(tokens) >= 3
        and is_valid_ident(tokens[1])
        and tokens[2].string in ("=", "[")
    ):
        return True
    if len(tokens) >= 3 and is_valid_ident(tokens[0]):
        if tokens[1].string == ":":
            return True
        if len(tokens) >= 4 and tokens[1].string == "?" and tokens[2].string == ":":
            return True
    return False


def split_visibility(
    tokens: list[tokenize.TokenInfo],
) -> tuple[str | None, list[tokenize.TokenInfo]]:
    """Strip a leading 'private'/'public' modifier if followed by a declarable construct."""
    if len(tokens) >= 2 and tokens[0].string in ("private", "public"):
        rest = tokens[1:]
        if is_declarable_start(rest):
            return tokens[0].string, rest
    return None, tokens


def with_private(stmt: Stmt, is_private: bool) -> Stmt:
    """Return stmt with is_private set when it is a declarable statement node."""
    if not is_private:
        return stmt
    if isinstance(stmt, (VarDeclStmt, TypeAliasStmt, FuncDef, ClassDef, InterfaceDef)):
        return replace(stmt, is_private=True)
    return stmt
