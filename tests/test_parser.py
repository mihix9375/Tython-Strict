"""Unit tests for the Tython type parser and statement/declaration parser."""

import ast
import io
import tokenize

import pytest

from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.diagnostics import TythonError
from tython.nodes import (
    AssignStmt,
    BreakStmt,
    ContinueStmt,
    ExprStmt,
    ForStmt,
    IfStmt,
    ImportFromStmt,
    ImportStmt,
    PassStmt,
    RaiseStmt,
    ReturnStmt,
    TryStmt,
    TypeAliasStmt,
    VarDeclStmt,
    WhileStmt,
)
from tython.parser import parse_source
from tython.type_nodes import (
    CallableTypeNode,
    DictShapeTypeNode,
    EllipsisTypeNode,
    LiteralTypeNode,
    NamedTypeNode,
    UnionTypeNode,
)
from tython.type_parser import parse_type_str, parse_type_tokens


def test_parse_type_annotations() -> None:
    """Parse primitives, generics, unions, literals, callables, ellipsis, and dict shapes."""
    u = parse_type_str("int | str | None")
    assert isinstance(u, UnionTypeNode) and len(u.members) == 3
    assert [m.name for m in u.members] == ["int", "str", "None"]  # type: ignore[attr-defined]

    tup = parse_type_str("tuple[int, ...]")
    assert isinstance(tup, NamedTypeNode) and isinstance(tup.args[1], EllipsisTypeNode)

    lit_one = parse_type_str('Literal["ok"]')
    assert isinstance(lit_one, LiteralTypeNode) and lit_one.value == "ok"

    lit_many = parse_type_str("Literal[1, -2, True]")
    assert isinstance(lit_many, UnionTypeNode)
    assert [m.value for m in lit_many.members] == [1, -2, True]  # type: ignore[attr-defined]

    cb = parse_type_str("Callable[[int, str], bool]")
    assert isinstance(cb, CallableTypeNode) and len(cb.params) == 2
    assert isinstance(cb.ret, NamedTypeNode) and cb.ret.name == "bool"

    toks = list(tokenize.generate_tokens(io.StringIO('{"id": int, "name"?: str}').readline))
    shape = parse_type_tokens(toks, "t.typy")
    assert isinstance(shape, DictShapeTypeNode) and len(shape.fields) == 2
    assert (shape.fields[0].key, shape.fields[0].required) == ("id", True)
    assert (shape.fields[1].key, shape.fields[1].required) == ("name", False)


def test_var_decls_and_assignments() -> None:
    """Parse const, let, typed declarations, reassignments, aug-assigns, and expressions."""
    src = (
        "const PI = 3.14\nconst MAX: int = 10\nlet count: int = 0\n"
        "let flag = True\nlet pending: str\nscore: float = 1.5\nlabel: str\n"
        "count = 1\nobj.val = 2\ncount += 3\ntype(flag)\n"
    )
    mod = parse_source(src, "vars.typy")
    assert len(mod.body) == 11
    c0, c1, l0, l1, l2, t0, t1 = mod.body[:7]
    assert isinstance(c0, VarDeclStmt) and c0.kind == "const" and c0.type_ann is None
    assert isinstance(c1, VarDeclStmt) and c1.kind == "const"
    assert isinstance(c1.type_ann, NamedTypeNode)
    assert isinstance(l0, VarDeclStmt) and l0.kind == "let" and l0.value is not None
    assert isinstance(l1, VarDeclStmt) and l1.kind == "let" and l1.type_ann is None
    assert isinstance(l2, VarDeclStmt) and l2.kind == "let" and l2.value is None
    assert isinstance(t0, VarDeclStmt) and t0.kind == "let" and t0.name == "score"
    assert isinstance(t1, VarDeclStmt) and t1.kind == "let" and t1.value is None
    assert isinstance(mod.body[7], AssignStmt) and mod.body[7].op is None
    assert isinstance(mod.body[8], AssignStmt) and isinstance(mod.body[8].target, ast.Attribute)
    assert isinstance(mod.body[9], AssignStmt) and mod.body[9].op == "+="
    assert isinstance(mod.body[10], ExprStmt) and mod.body[10].value.lineno == 11


def test_type_alias_and_interface() -> None:
    """Parse generic type aliases with dict shapes and interfaces with optional fields/methods."""
    src = (
        'type Pair[T, U] = dict[T, U]\n'
        'type User = {\n    "id": int,\n    "name"?: str,\n}\n'
        'interface Repo[T]:\n    prefix?: str\n    count: int\n'
        '    def get(self, id: int) -> T | None:\n        ...\n'
        '    def clear(self) -> None: pass\n'
    )
    mod = parse_source(src, "types.typy")
    alias_gen, alias_dict, iface = mod.body
    assert isinstance(alias_gen, TypeAliasStmt) and alias_gen.type_params == ("T", "U")
    assert isinstance(alias_dict, TypeAliasStmt) and isinstance(alias_dict.value, DictShapeTypeNode)
    assert isinstance(iface, InterfaceDef) and iface.name == "Repo" and iface.type_params == ("T",)
    assert [(f.name, f.optional) for f in iface.fields] == [("prefix", True), ("count", False)]
    assert len(iface.methods) == 2 and isinstance(iface.methods[0].ret, UnionTypeNode)
    assert iface.methods[1].name == "clear" and len(iface.methods[1].params) == 1


def test_functions_classes_decorators_and_imports() -> None:
    """Parse imports, decorators, generic async/sync functions, and generic classes."""
    src = (
        "import os, sys as s\nfrom pkg.sub import item as it\n"
        "@boundary\nasync def fetch[T](url: str, retries: int = 3) -> T:\n    return url\n"
        "@dataclass\nclass Box[T](Base):\n    label?: str\n    value: T\n"
        "    def unwrap(self) -> T:\n        return self.value\n"
    )
    mod = parse_source(src, "decls.typy")
    imp1, imp2, fn, cls = mod.body
    assert isinstance(imp1, ImportStmt) and imp1.names == (("os", None), ("sys", "s"))
    assert isinstance(imp2, ImportFromStmt) and imp2.module == "pkg.sub" and imp2.level == 0
    assert isinstance(fn, FuncDef) and fn.is_async and fn.type_params == ("T",)
    assert len(fn.decorators) == 1 and len(fn.params) == 2 and fn.params[1].default is not None
    assert isinstance(cls, ClassDef) and cls.name == "Box" and cls.type_params == ("T",)
    assert len(cls.bases) == 1 and len(cls.decorators) == 1
    assert len(cls.fields) == 2 and len(cls.methods) == 1


def test_control_flow_statements() -> None:
    """Parse if/elif/else, while, for, try/except/finally, break, continue, pass, raise."""
    src = (
        "if x > 0:\n    pass\nelif x == 0:\n    return 0\nelse:\n    raise ValueError()\n"
        "while cond:\n    break\nfor k, v in items:\n    continue\n"
        "try:\n    work()\nexcept KeyError as err:\n    handle(err)\nfinally:\n    cleanup()\n"
    )
    mod = parse_source(src, "ctrl.typy")
    if_s, wh_s, for_s, try_s = mod.body
    assert isinstance(if_s, IfStmt) and isinstance(if_s.body[0], PassStmt)
    assert len(if_s.orelse) == 1 and isinstance(if_s.orelse[0], IfStmt)
    nested_if = if_s.orelse[0]
    assert isinstance(nested_if.body[0], ReturnStmt) and isinstance(nested_if.orelse[0], RaiseStmt)
    assert isinstance(wh_s, WhileStmt) and isinstance(wh_s.body[0], BreakStmt)
    assert isinstance(for_s, ForStmt) and isinstance(for_s.body[0], ContinueStmt)
    assert isinstance(try_s, TryStmt) and len(try_s.handlers) == 1
    assert try_s.handlers[0].name == "err" and len(try_s.finalbody) == 1


@pytest.mark.parametrize(
    "bad_src",
    [
        "const x: int",
        "let y",
        "if x:\ny = 1",
        "elif x:\n    pass",
        "@dec\nconst x = 1",
        "interface Bad:\n    let x = 1",
        "interface BadM:\n    def f(self) -> int:\n        return 1",
        "try:\n    pass",
        "x = ",
    ],
)
def test_syntax_errors_raise_tython_error(bad_src: str) -> None:
    """Invalid source syntax, indentation, or declarations raise TythonError with TY001."""
    with pytest.raises(TythonError) as exc_info:
        parse_source(bad_src, "bad.typy")
    assert exc_info.value.diagnostics[0].code == "TY001"


@pytest.mark.parametrize("bad_type", ["", "list[]", "A |", "{123: int}", "Literal[1.5]", "int str"])
def test_type_syntax_errors_raise_tython_error(bad_type: str) -> None:
    """Invalid type annotations raise TythonError with TY001."""
    with pytest.raises(TythonError) as exc_info:
        parse_type_str(bad_type, "bad_type.typy")
    assert exc_info.value.diagnostics[0].code == "TY001"
