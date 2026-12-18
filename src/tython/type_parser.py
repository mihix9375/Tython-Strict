"""Parser for Tython type annotation strings and token streams."""

import ast
import io
import tokenize
from collections.abc import Callable
from typing import NoReturn

from tython import type_nodes as tn
from tython.diagnostics import Diagnostic, TythonError

_SKIP = frozenset({
    tokenize.ENCODING, tokenize.ENDMARKER, tokenize.NL,
    tokenize.NEWLINE, tokenize.INDENT, tokenize.DEDENT, tokenize.COMMENT,
})


def _shift_tok(tok: tokenize.TokenInfo, bl: int, bc: int) -> tokenize.TokenInfo:
    """Shift a token's 1-based line and 0-based col relative to a base location."""
    sl, sc, el, ec = *tok.start, *tok.end
    s_pos = (sl + bl - 1, sc + (bc - 1 if sl == 1 else 0))
    e_pos = (el + bl - 1, ec + (bc - 1 if el == 1 else 0))
    return tokenize.TokenInfo(tok.type, tok.string, s_pos, e_pos, tok.line)


def parse_type_str(
    src: str, filename: str = "<type>", base_line: int = 1, base_col: int = 1
) -> tn.TypeNode:
    """Parse a Tython type annotation string into a TypeNode AST."""
    try:
        raw = list(tokenize.generate_tokens(io.StringIO(src).readline))
    except (tokenize.TokenError, IndentationError) as err:
        msg = str(err.args[0] if err.args else err)
        raise TythonError((Diagnostic(filename, base_line, base_col, "TY001", msg),)) from err
    return parse_type_tokens([_shift_tok(t, base_line, base_col) for t in raw], filename)


def parse_type_tokens(tokens: list[tokenize.TokenInfo], filename: str) -> tn.TypeNode:
    """Parse a list of tokenize.TokenInfo tokens into a TypeNode AST."""
    filtered = [t for t in tokens if t.type not in _SKIP]
    if not filtered:
        raise TythonError((Diagnostic(filename, 1, 1, "TY001", "Empty type annotation"),))
    parser = _TypeParser(filtered, filename)
    node = parser.parse_union()
    if parser.pos < len(parser.tokens):
        parser.error(parser.peek(), f"Unexpected token {parser.peek().string!r} in type annotation")
    return node


class _TypeParser:
    """Recursive-descent parser for Tython type annotations."""

    def __init__(self, tokens: list[tokenize.TokenInfo], filename: str) -> None:
        self.tokens = tokens
        self.filename = filename
        self.pos = 0

    def peek(self) -> tokenize.TokenInfo:
        """Return the current token or raise TY001 on unexpected EOF."""
        if self.pos >= len(self.tokens):
            self.error(self.tokens[-1], "Unexpected end of type annotation")
        return self.tokens[self.pos]

    def advance(self) -> tokenize.TokenInfo:
        """Consume and return the current token."""
        tok = self.peek()
        self.pos += 1
        return tok

    def match(self, op: str) -> bool:
        """Consume current token if its string matches op."""
        if self.pos < len(self.tokens) and self.tokens[self.pos].string == op:
            self.pos += 1
            return True
        return False

    def expect(self, op: str) -> None:
        """Consume an expected token or raise TY001."""
        tok = self.peek()
        if tok.string != op:
            self.error(tok, f"Expected {op!r}, got {tok.string!r}")
        self.pos += 1

    def error(self, tok: tokenize.TokenInfo, msg: str) -> NoReturn:
        """Raise TythonError with TY001 at the token's source location."""
        diag = Diagnostic(self.filename, tok.start[0], tok.start[1] + 1, "TY001", msg)
        raise TythonError((diag,))

    def _delimited[T](self, closing: str, item_fn: Callable[[], T]) -> list[T]:
        """Parse comma-separated items terminated by closing delimiter."""
        items: list[T] = []
        while not self.match(closing):
            items.append(item_fn())
            if not self.match(","):
                self.expect(closing)
                break
        return items

    def parse_union(self) -> tn.TypeNode:
        """Parse a union type expression A | B | ..."""
        members = [self.parse_atom()]
        while self.match("|"):
            members.append(self.parse_atom())
        if len(members) == 1:
            return members[0]
        return tn.UnionTypeNode(
            tuple(members), getattr(members[0], "line", 1), getattr(members[0], "col", 1)
        )

    def parse_atom(self) -> tn.TypeNode:
        """Parse a primary type node."""
        tok = self.peek()
        if tok.string == "{":
            open_tok = self.advance()
            fields = self._delimited("}", self._parse_dict_field)
            return tn.DictShapeTypeNode(tuple(fields), open_tok.start[0], open_tok.start[1] + 1)
        if tok.string == "(":
            self.advance()
            inner = self.parse_union()
            self.expect(")")
            return inner
        if tok.string == "...":
            self.advance()
            return tn.EllipsisTypeNode(tok.start[0], tok.start[1] + 1)
        if tok.type == tokenize.NAME:
            return self._parse_named()
        self.error(tok, f"Unexpected token {tok.string!r} in type annotation")

    def _parse_named(self) -> tn.TypeNode:
        """Parse a named type, dotted type, generic application, Literal, or Callable."""
        first = self.advance()
        line, col = first.start[0], first.start[1] + 1
        parts = [first.string]
        while self.match("."):
            nxt = self.peek()
            if nxt.type != tokenize.NAME:
                self.error(nxt, f"Expected identifier after '.', got {nxt.string!r}")
            parts.append(self.advance().string)
        name = ".".join(parts)
        if not self.match("["):
            return tn.NamedTypeNode(name, (), line, col)
        if name in ("Literal", "typing.Literal"):
            items = self._delimited("]", self._parse_literal_item)
            if not items:
                self.error(self.tokens[self.pos - 1], "Literal[...] requires at least one value")
            return items[0] if len(items) == 1 else tn.UnionTypeNode(tuple(items), line, col)
        if name in ("Callable", "typing.Callable"):
            return self._parse_callable(line, col)
        args = self._delimited("]", self.parse_union)
        if not args:
            self.error(self.tokens[self.pos - 1], "Expected at least one type argument")
        return tn.NamedTypeNode(name, tuple(args), line, col)

    def _parse_literal_item(self) -> tn.LiteralTypeNode:
        """Parse a single int, str, or bool literal value inside Literal[...]."""
        tok = self.peek()
        line, col = tok.start[0], tok.start[1] + 1
        neg = self.match("-")
        cur = self.peek()
        if not neg and cur.type == tokenize.NAME and cur.string in ("True", "False"):
            return tn.LiteralTypeNode(self.advance().string == "True", line, col)
        if cur.type == tokenize.STRING and not neg:
            val = ast.literal_eval(self.advance().string)
            if isinstance(val, str):
                return tn.LiteralTypeNode(val, line, col)
        elif cur.type == tokenize.NUMBER:
            val = ast.literal_eval(self.advance().string)
            if isinstance(val, int) and not isinstance(val, bool):
                return tn.LiteralTypeNode(-val if neg else val, line, col)
        self.error(cur, f"Invalid literal {cur.string!r} in Literal[...]")

    def _parse_callable(self, line: int, col: int) -> tn.CallableTypeNode:
        """Parse Callable[[Param1, ...], Ret] type annotation."""
        if self.match("..."):
            p = self.tokens[self.pos - 1]
            params: tuple[tn.TypeNode, ...] = (tn.EllipsisTypeNode(p.start[0], p.start[1] + 1),)
        else:
            self.expect("[")
            params = tuple(self._delimited("]", self.parse_union))
        self.expect(",")
        ret = self.parse_union()
        self.match(",")
        self.expect("]")
        return tn.CallableTypeNode(params, ret, line, col)

    def _parse_dict_field(self) -> tn.DictShapeFieldNode:
        """Parse one entry '"key"?: Type' inside a dict shape."""
        key_tok = self.peek()
        if key_tok.type != tokenize.STRING:
            self.error(key_tok, f"Expected string key in dict shape, got {key_tok.string!r}")
        key_val = ast.literal_eval(self.advance().string)
        if not isinstance(key_val, str):
            self.error(key_tok, "Dict shape key must be a string")
        req = not self.match("?")
        self.expect(":")
        return tn.DictShapeFieldNode(
            key_val, self.parse_union(), req, key_tok.start[0], key_tok.start[1] + 1
        )
