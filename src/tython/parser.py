"""Main recursive-descent parser for Tython (.typy) source files."""

import ast
import tokenize

from tython._match_parser import is_match_header, parse_match
from tython._vis_parser import split_visibility, with_private
from tython.class_parser import parse_class_def, parse_interface
from tython.ctrl_parser import parse_for, parse_if, parse_try, parse_while
from tython.decl_parser import parse_func_def
from tython.nodes import ModuleNode, Stmt
from tython.parser_utils import parse_expr, syntax_error, tokenize_source
from tython.stmt_parser import parse_simple_stmt


def parse_source(source: str, filename: str = "<input>") -> ModuleNode:
    """Parse a Tython source string into a ModuleNode AST."""
    lines, tokens = tokenize_source(source, filename)
    return _Parser(lines, tokens, filename).parse_module()


class _Parser:
    """Token-driven statement and block parser for Tython."""

    def __init__(self, lines: list[str], tokens: list[tokenize.TokenInfo], filename: str) -> None:
        self.lines = lines
        self.tokens = tokens
        self.filename = filename
        self.pos = 0

    def at_end(self) -> bool:
        """Return True if at ENDMARKER or past the token stream."""
        return self.pos >= len(self.tokens) or self.tokens[self.pos].type == tokenize.ENDMARKER

    def at_dedent(self) -> bool:
        """Return True if the current token is DEDENT."""
        return self.pos < len(self.tokens) and self.tokens[self.pos].type == tokenize.DEDENT

    def peek_token_str(self) -> str:
        """Return the string of the current token, or empty string at EOF."""
        return "" if self.pos >= len(self.tokens) else self.tokens[self.pos].string

    def expect_indent(self) -> None:
        """Consume an INDENT token or raise TY001."""
        if self.pos >= len(self.tokens) or self.tokens[self.pos].type != tokenize.INDENT:
            tok = self.tokens[min(self.pos, len(self.tokens) - 1)]
            syntax_error(self.filename, tok.start[0], tok.start[1] + 1, "Expected indented block")
        self.pos += 1

    def consume_dedent(self) -> bool:
        """Consume a DEDENT token if present and return True."""
        if self.at_dedent():
            self.pos += 1
            return True
        return False

    def _scan_line_end(self) -> int:
        """Return index of the end of the current logical line."""
        if self.at_end() or self.at_dedent():
            tok = self.tokens[min(self.pos, len(self.tokens) - 1)]
            syntax_error(self.filename, tok.start[0], tok.start[1] + 1, "Unexpected end of block")
        if self.tokens[self.pos].type == tokenize.INDENT:
            tok = self.tokens[self.pos]
            syntax_error(self.filename, tok.start[0], tok.start[1] + 1, "Unexpected indentation")
        idx = self.pos
        while idx < len(self.tokens) and self.tokens[idx].type not in (
            tokenize.NEWLINE, tokenize.DEDENT, tokenize.ENDMARKER
        ):
            if self.tokens[idx].type == tokenize.INDENT:
                tok = self.tokens[idx]
                syntax_error(self.filename, tok.start[0], tok.start[1] + 1, "Unexpected indent")
            idx += 1
        return idx

    def peek_line(self) -> list[tokenize.TokenInfo]:
        """Return the tokens of the next logical line without advancing."""
        return self.tokens[self.pos : self._scan_line_end()]

    def read_logical_line(self) -> list[tokenize.TokenInfo]:
        """Consume and return the tokens of the next logical line."""
        end = self._scan_line_end()
        line_toks = self.tokens[self.pos : end]
        has_nl = end < len(self.tokens) and self.tokens[end].type == tokenize.NEWLINE
        self.pos = end + (1 if has_nl else 0)
        return line_toks

    def parse_module(self) -> ModuleNode:
        """Parse top-level statements into a ModuleNode."""
        stmts: list[Stmt] = []
        while not self.at_end():
            stmts.append(self.parse_stmt())
        return ModuleNode(tuple(stmts))

    def parse_suite(self, inline: list[tokenize.TokenInfo]) -> tuple[Stmt, ...]:
        """Parse either an inline single-line statement or an indented block."""
        if inline:
            return (parse_simple_stmt(self, inline),)
        self.expect_indent()
        stmts: list[Stmt] = []
        while not self.consume_dedent():
            stmts.append(self.parse_stmt())
        return tuple(stmts)

    def parse_stmt(self) -> Stmt:
        """Parse a single statement, including decorators and compound blocks."""
        decorators: list[ast.expr] = []
        while not self.at_end() and not self.at_dedent() and self.peek_token_str() == "@":
            dec_toks = self.read_logical_line()
            if len(dec_toks) < 2:
                tok = dec_toks[0]
                syntax_error(self.filename, tok.start[0], tok.start[1] + 1, "Empty decorator")
            decorators.append(parse_expr(dec_toks[1:], self.lines, self.filename))
        line_toks = self.read_logical_line()
        vis, mod_toks = split_visibility(line_toks)
        is_priv = vis == "private"
        line, col = line_toks[0].start[0], line_toks[0].start[1] + 1
        kw = mod_toks[0].string
        if kw == "async" and len(mod_toks) >= 2 and mod_toks[1].string == "def":
            return with_private(
                parse_func_def(self, mod_toks[1:], tuple(decorators), True, line, col), is_priv
            )
        if kw == "def":
            return with_private(
                parse_func_def(self, mod_toks, tuple(decorators), False, line, col), is_priv
            )
        if kw == "class":
            return with_private(
                parse_class_def(self, mod_toks, tuple(decorators), line, col), is_priv
            )
        if decorators:
            syntax_error(self.filename, line, col, "Decorators only apply to def or class")
        if kw == "interface" and len(mod_toks) >= 2 and mod_toks[1].type == tokenize.NAME:
            return with_private(parse_interface(self, mod_toks, line, col), is_priv)
        if vis is None and kw == "if":
            return parse_if(self, line_toks, line, col)
        if vis is None and kw == "while":
            return parse_while(self, line_toks, line, col)
        if vis is None and kw == "for":
            return parse_for(self, line_toks, line, col)
        if vis is None and kw == "try":
            return parse_try(self, line_toks, line, col)
        if vis is None and is_match_header(line_toks):
            return parse_match(self, line_toks, line, col)
        if vis is None and kw in ("elif", "else", "except", "finally"):
            syntax_error(self.filename, line, col, f"Unexpected {kw!r} without matching header")
        return parse_simple_stmt(self, line_toks)
