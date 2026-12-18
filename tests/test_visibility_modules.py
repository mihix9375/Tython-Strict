"""Tests for private/public visibility, multi-module .typy resolution, and .pyi stubs."""

from pathlib import Path

import pytest

from tython.checker import check_source
from tython.cli import main
from tython.decl_nodes import ClassDef, FuncDef, InterfaceDef
from tython.diagnostics import TythonError
from tython.emitter import emit_pyi, emit_python
from tython.module_loader import ModuleLoader
from tython.nodes import AssignStmt, IfStmt, TypeAliasStmt, VarDeclStmt
from tython.parser import parse_source


def _codes(
    src: str, filename: str = "<input>", loader: ModuleLoader | None = None
) -> list[str]:
    """Return diagnostic codes produced by check_source."""
    return [d.code for d in check_source(src, filename, loader=loader).diagnostics]


def test_visibility_parsing_and_soft_keywords() -> None:
    """Parse private/public modifiers without breaking 'private'/'public' variable names."""
    src = (
        "private = 1\n"
        "public: int = 2\n"
        "private const SECRET: int = 42\n"
        "public let count: int = 0\n"
        "private type Hidden = int\n"
        "private interface Internal:\n    id: int\n"
        "private async def fetch() -> int:\n    return 1\n"
        "if True:\n    private let nested: int = 3\n"
        "class Box:\n"
        "    private val: int\n"
        "    private tag ?: str\n"
        "    public name: str\n"
        "    private def _get(self) -> int:\n        return self.val\n"
    )
    mod = parse_source(src)
    assert isinstance(mod.body[0], AssignStmt)
    assert isinstance(mod.body[1], VarDeclStmt) and not mod.body[1].is_private
    assert isinstance(mod.body[2], VarDeclStmt) and mod.body[2].is_private
    assert isinstance(mod.body[3], VarDeclStmt) and not mod.body[3].is_private
    assert isinstance(mod.body[4], TypeAliasStmt) and mod.body[4].is_private
    assert isinstance(mod.body[5], InterfaceDef) and mod.body[5].is_private
    assert isinstance(mod.body[6], FuncDef) and mod.body[6].is_private and mod.body[6].is_async
    assert isinstance(mod.body[7], IfStmt)
    assert isinstance(mod.body[7].body[0], VarDeclStmt) and mod.body[7].body[0].is_private
    cls = mod.body[8]
    assert isinstance(cls, ClassDef)
    assert [f.is_private for f in cls.fields] == [True, True, False]
    assert cls.methods[0].is_private

    for bad in (
        "interface I:\n    private x: int\n",
        "interface I:\n    private def f(self) -> None:\n        pass\n",
    ):
        with pytest.raises(TythonError) as exc:
            parse_source(bad)
        assert exc.value.diagnostics[0].code == "TY001"


def test_class_privacy_interface_exclusion_and_emission() -> None:
    """Enforce TY211 on private class members, exclude from interfaces, and omit from .pyi."""
    src = (
        "interface HasSecret:\n    secret: int\n    def reveal(self) -> int:\n        ...\n"
        "private const API_KEY: str = 'k'\n"
        "private def _helper() -> int:\n    return 1\n"
        "class Vault:\n"
        "    private secret: int = 10\n"
        "    public label: str = 'v'\n"
        "    private def _read(self) -> int:\n        return self.secret\n"
        "    def reveal(self) -> int:\n        self.secret = self.secret + 1\n"
        "        return self._read()\n"
        "v: Vault = Vault()\n"
        "ok: int = v.reveal()\n"
    )
    res = check_source(src)
    assert res.diagnostics == ()

    py_out = emit_python(res)
    assert "private " not in py_out and "public " not in py_out
    assert "secret: int = 10" in py_out and "def _read(self) -> int:" in py_out

    pyi_out = emit_pyi(res)
    assert "API_KEY" not in pyi_out and "_helper" not in pyi_out
    assert "_read" not in pyi_out
    vault_stub = pyi_out.split("class Vault:", 1)[1].split("\nv:", 1)[0]
    assert "secret" not in vault_stub
    assert "label: str" in pyi_out and "def reveal(self) -> int: ..." in pyi_out

    assert _codes(src + "bad1: int = v.secret\n") == ["TY211"]
    assert _codes(src + "bad2: int = v._read()\n") == ["TY211"]
    assert _codes(src + "v.secret = 99\n") == ["TY211"]
    assert _codes(src + "hs: HasSecret = v\n") == ["TY204"]


def test_multimodule_typy_imports_and_errors(tmp_path: Path) -> None:
    """Resolve .typy imports, dotted ModuleType access, TY211, TY104, and TY103 cycles."""
    pkg = tmp_path / "pkg"
    pkg.mkdir()
    (pkg / "__init__.typy").write_text("", encoding="utf-8")
    (pkg / "sub.typy").write_text(
        "from ..helper import greet\ndef shout(s: str) -> str:\n    return greet(s)\n",
        encoding="utf-8",
    )
    (tmp_path / "helper.typy").write_text(
        "private const KEY: str = 's'\n"
        "private class Hidden:\n    x: int = 1\n"
        "class User:\n    name: str\n    def __init__(self, name: str) -> None:\n"
        "        self.name = name\n"
        "def greet(name: str) -> str:\n    return f'hi {name}'\n",
        encoding="utf-8",
    )
    main_p = tmp_path / "main.typy"
    ok_src = (
        "import helper\nfrom helper import User, greet\nfrom .pkg.sub import shout\n"
        "u1: User = User('Ada')\nu2: helper.User = helper.User('Bob')\n"
        "msg: str = greet(u1.name) + helper.greet(u2.name) + shout('x')\n"
    )
    assert _codes(ok_src, str(main_p)) == []
    assert _codes("from helper import KEY\n", str(main_p)) == ["TY211"]
    assert _codes("from helper import Hidden\n", str(main_p)) == ["TY211"]
    assert _codes("from helper import missing\n", str(main_p)) == ["TY104"]
    assert _codes("import helper\nx: str = helper.KEY\n", str(main_p)) == ["TY211"]
    assert _codes("import helper\nx: helper.Hidden\n", str(main_p)) == ["TY211"]
    assert _codes("import helper\nx: int = helper.nope\n", str(main_p)) == ["TY204"]
    assert _codes("import helper\nx: helper.Nope\n", str(main_p)) == ["TY102"]

    (tmp_path / "cyc_a.typy").write_text("from cyc_b import b\nconst a: int = 1\n")
    (tmp_path / "cyc_b.typy").write_text("from cyc_a import a\nconst b: int = 2\n")
    diags = check_source(
        (tmp_path / "cyc_a.typy").read_text(), str(tmp_path / "cyc_a.typy")
    ).diagnostics
    assert any(d.code == "TY103" for d in diags)


def test_pyi_stub_loading_and_priority(tmp_path: Path) -> None:
    """Load .pyi stubs (def, class, TypedDict, Protocol, TypeAlias) and prefer .typy."""
    (tmp_path / "extlib.pyi").write_text(
        "from typing import Final, NotRequired, Protocol, TypedDict\n"
        "VERSION: Final[int]\n"
        "type UserId = int\n"
        "class Config(TypedDict):\n    host: str\n    port: NotRequired[int]\n"
        "class Greeter(Protocol):\n    def greet(self, name: str) -> str: ...\n"
        "class Client:\n    host: str\n    def __init__(self, host: str) -> None: ...\n"
        "    def greet(self, name: str) -> str: ...\n"
        "def add(a: int, b: int = ...) -> int: ...\n",
        encoding="utf-8",
    )
    main_p = tmp_path / "app.typy"
    good = (
        "from extlib import Client, Config, Greeter, VERSION, UserId, add\n"
        "uid: UserId = VERSION\n"
        "cfg: Config = {'host': 'localhost'}\n"
        "c: Client = Client('localhost')\n"
        "g: Greeter = c\n"
        "res: int = add(uid) + len(g.greet(cfg['host']))\n"
    )
    assert _codes(good, str(main_p)) == []
    assert _codes(
        "from extlib import add\nx: str = add('bad')\n", str(main_p)
    ) == ["TY204", "TY204"]

    (tmp_path / "mod.pyi").write_text("def val() -> str: ...\n", encoding="utf-8")
    (tmp_path / "mod.typy").write_text("def val() -> int:\n    return 7\n", encoding="utf-8")
    loader = ModuleLoader((tmp_path,))
    assert _codes("from mod import val\nx: int = val()\n", loader=loader) == []


def test_cli_run_multifile_project(
    tmp_path: Path, capfd: pytest.CaptureFixture[str]
) -> None:
    """Execute 'tython run main.typy' resolving and emitting local .typy dependencies."""
    pkg = tmp_path / "pkg"
    pkg.mkdir()
    (pkg / "__init__.typy").write_text("", encoding="utf-8")
    (pkg / "math_ops.typy").write_text("def mul(a: int, b: int) -> int:\n    return a * b\n")
    (tmp_path / "helper.typy").write_text(
        "class Box:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n"
        "def greet(who: str) -> str:\n    return f'Hello {who}'\n"
    )
    main_p = tmp_path / "main.typy"
    main_p.write_text(
        "from helper import Box, greet\nfrom pkg.math_ops import mul\n"
        "b: Box = Box(mul(3, 4))\nprint(f'{greet(\"Tython\")}:{b.v}')\n",
        encoding="utf-8",
    )
    assert main(["check", str(tmp_path)]) == 0
    assert main(["run", str(main_p)]) == 0
    assert "Hello Tython:12" in capfd.readouterr().out
