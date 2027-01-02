//! Regression tests for #288 (`.pyi` overloads, `TypeVar`, quotes, `sys.version_info`, aliases, recovery).

use crate::common::TestProject;

#[test]
fn issue_288_pyi_overloads_typevar_quotes_version_info_and_aliases()
{
    let proj = TestProject::new("i288_pyi");
    proj.file("ov/__init__.pyi", concat!(
        "from typing import overload\n",
        "@overload\ndef f(x: int) -> int: ...\n",
        "@overload\ndef f(x: str) -> str: ...\n",
    ));
    proj.file("tv/__init__.pyi", "from typing import TypeVar\nT = TypeVar(\"T\")\ndef f(x: T) -> T: ...\n");
    proj.file("qt/__init__.pyi", "class A:\n    def me(self) -> \"A\": ...\n    def n(self) -> int: ...\n");
    proj.file("vi/__init__.pyi", concat!(
        "import sys\n",
        "if sys.version_info >= (3, 11):\n    def f(x: int) -> int: ...\n",
        "else:\n    def f(x: str) -> str: ...\n",
    ));
    proj.file("al/__init__.pyi", "from typing import TypeAlias\nI: TypeAlias = int\nJ = int\ndef f(x: I) -> J: ...\n");
    proj.file("main.typy", concat!(
        "import ov\nimport tv\nimport qt\nimport vi\nimport al\n",
        "print(ov.f(1) + 1, ov.f(\"a\") + \"b\", tv.f(1) + 1, qt.A().me().n() + 1, vi.f(1) + 1, al.f(1) + 1)\n",
    ));
    let res = proj.check("main.typy");
    assert!(res.diagnostics.is_empty(), "i288 errors: {:?}", res.diagnostics);

    let bad = proj.file("bad_ov.typy", "import ov\nprint(ov.f(1) + \"x\")\n");
    let _ = bad;
    let bad_res = proj.check("bad_ov.typy");
    assert!(bad_res.diagnostics.iter().any(|d| d.code == "TY204"), "{:?}", bad_res.diagnostics);
}

#[test]
fn issue_288_pyi_fault_tolerant_recovery_keeps_valid_symbols()
{
    let proj = TestProject::new("i288_recover");
    proj.file("dirty/__init__.pyi", concat!(
        "PI = 3.14\n",
        "def broken(x: @@@) -> int: ...\n",
        "def add(a: int, b: int) -> int: ...\n",
    ));
    proj.file("main.typy", concat!(
        "import dirty\n",
        "const p: float = dirty.PI\n",
        "const n: int = dirty.add(1, 2)\n",
        "print(p, n)\n",
    ));
    let res = proj.check("main.typy");
    assert!(res.diagnostics.is_empty(), "i288 recovery errors: {:?}", res.diagnostics);
}
