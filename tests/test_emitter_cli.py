"""End-to-end tests for Tython emitter (.py / .pyi), @boundary runtime, and CLI."""

import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from tython.checker import check_source
from tython.cli import main
from tython.emitter import emit_pyi, emit_python

_SAMPLE_SRC = '''type UserId = int
type Bad = never
type AnyBox = unknown
type User = {"id": int, "name"?: str}

interface Greeter:
    label: str
    nick?: str
    def greet(self, prefix: str) -> str:
        ...

@dataclass
class Person:
    label: str
    nick?: str
    def greet(self, prefix: str) -> str:
        return prefix + self.label

const LIMIT: int = 10
const INFERRED = [1, 2, 3]
let count: int = 0

def accept_shape(u: {"id": int, "name"?: str}, g: Greeter) -> int:
    return u["id"]

def dup_shape(u: {"id": int, "name"?: str}) -> int:
    return u["id"]
'''

_BOUNDARY_SRC = '''type Payload = {"id": int, "tag"?: str}

interface TagSource:
    tag: str

class Box:
    tag: str
    def __init__(self, tag: str) -> None:
        self.tag = tag
    @boundary
    def add(self, n: int, raw: unknown, src: TagSource) -> int:
        """Add n."""
        return n + 1

@boundary
def process(p: Payload, mode: Literal["fast", "safe"], items: list[int]) -> int:
    """Process payload."""
    return p["id"] + len(items)
'''


def test_emit_python_and_pyi_constructs() -> None:
    """Verify TypedDict hoisting, Protocol, PEP 695 type aliases, Final, and ClassDef."""
    res = check_source(_SAMPLE_SRC, "sample.typy")
    assert res.diagnostics == ()

    py_code = emit_python(res)
    assert "from dataclasses import dataclass" in py_code
    assert "from typing import Final, Never, NotRequired, Protocol, TypedDict" in py_code
    assert "class _TythonDict_1(TypedDict):" in py_code
    assert "_TythonDict_2" not in py_code
    assert "class User(TypedDict):" in py_code
    assert "name: NotRequired[str]" in py_code
    assert "type UserId = int" in py_code
    assert "type Bad = Never" in py_code
    assert "type AnyBox = object" in py_code
    assert "class Greeter(Protocol):" in py_code
    assert "nick: str | None\n" in py_code
    assert "nick: str | None = None" in py_code
    assert "LIMIT: Final[int] = 10" in py_code
    assert "INFERRED: Final[list[int]] = [1, 2, 3]" in py_code
    assert "count: int = 0" in py_code

    ns: dict[str, object] = {}
    exec(compile(py_code, "sample.py", "exec"), ns)
    person_cls = ns["Person"]
    assert callable(person_cls)
    p = person_cls("ada")
    assert p.nick is None
    assert p.greet("hi ") == "hi ada"

    pyi_code = emit_pyi(res)
    assert "LIMIT: Final[int]" in pyi_code
    assert "count: int" in pyi_code
    assert "class User(TypedDict):" in pyi_code
    assert "class Greeter(Protocol):" in pyi_code
    assert "def accept_shape(u: _TythonDict_1, g: Greeter) -> int: ..." in pyi_code


def test_boundary_runtime_enforcement_e2e(tmp_path: Path) -> None:
    """Verify @boundary runtime checks in standalone and non-standalone modes."""
    res = check_source(_BOUNDARY_SRC, "b.typy")
    assert res.diagnostics == ()

    standalone_py = emit_python(res, standalone_runtime=True)
    assert "@boundary" not in standalone_py
    assert "def _tython_check(" in standalone_py
    assert standalone_py.index("'Process payload.'") < standalone_py.index("'process(p)'")

    ns: dict[str, object] = {}
    exec(compile(standalone_py, "b.py", "exec"), ns)
    process_fn, box_cls = ns["process"], ns["Box"]
    assert callable(process_fn) and callable(box_cls)
    assert process_fn({"id": 5}, "fast", [1, 2]) == 7
    box = box_cls("ok")
    assert box.add(3, object(), box) == 4

    for bad_args in [
        ({"id": True}, "fast", [1]),
        ({}, "fast", [1]),
        ({"id": 1}, "slow", [1]),
        ({"id": 1}, "fast", [False]),
    ]:
        with pytest.raises(TypeError):
            process_fn(*bad_args)
    with pytest.raises(TypeError):
        box.add(True, "any", box)

    non_standalone = emit_python(res, standalone_runtime=False)
    assert "from tython.runtime import _tython_check" in non_standalone
    (tmp_path / "b_imp.py").write_text(non_standalone, encoding="utf-8")
    proc = subprocess.run(
        [sys.executable, "-c", "import b_imp; assert b_imp.process({'id': 2}, 'safe', [9]) == 3"],
        cwd=tmp_path,
        env={"PYTHONPATH": str(Path("E:/research/Tython/src"))},
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr


def test_emitted_python_passes_ruff(tmp_path: Path) -> None:
    """Verify emitted .py files pass ruff check with 0 errors."""
    ruff_bin = shutil.which("ruff")
    assert ruff_bin is not None
    src = (
        'type Opts = {"count": int, "label"?: str}\n\n'
        "@dataclass\nclass Item:\n    name: str\n    note?: str\n\n"
        '@boundary\ndef run_job(opts: Opts, xs: list[int], item: Item) -> int:\n'
        '    """Run job."""\n    if opts["count"] > 0:\n'
        '        return opts["count"] + len(xs)\n    return 0\n'
    )
    res = check_source(src, "lint.typy")
    assert res.diagnostics == ()
    for idx, standalone in enumerate((True, False)):
        target = tmp_path / f"lint_{idx}.py"
        target.write_text(emit_python(res, standalone_runtime=standalone), encoding="utf-8")
        proc = subprocess.run([ruff_bin, "check", str(target)], capture_output=True, text=True)
        assert proc.returncode == 0, proc.stdout + proc.stderr


def test_cli_check_build_and_run(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    """Test tython check, build (--emit-pyi), and run commands on valid and invalid files."""
    pkg = tmp_path / "pkg"
    pkg.mkdir()
    good = pkg / "app.typy"
    good.write_text(
        "from sys import argv\n\n@boundary\ndef double(n: int) -> int:\n    return n * 2\n"
        "if isinstance(argv, list) and len(argv) > 1:\n    print(double(int(argv[1])))\n",
        encoding="utf-8",
    )
    assert main(["check", str(pkg)]) == 0
    assert "Checked 1 file(s): 0 errors" in capsys.readouterr().out

    out_dir = tmp_path / "dist"
    assert main(["build", str(pkg), "-o", str(out_dir), "--emit-pyi"]) == 0
    assert (out_dir / "app.py").is_file()
    assert (out_dir / "app.pyi").is_file()
    assert main(["run", str(good), "--", "21"]) == 0

    bad = pkg / "bad.typy"
    bad.write_text("const x: int = 'oops'\n", encoding="utf-8")
    assert main(["check", str(bad)]) == 1
    assert "TY204" in capsys.readouterr().err

    fail_out = tmp_path / "fail_dist"
    assert main(["build", str(pkg), "-o", str(fail_out)]) == 1
    assert not fail_out.exists()
    assert main(["run", str(bad)]) == 1
