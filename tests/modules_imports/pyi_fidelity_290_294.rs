//! Regression tests for #290 (`.pyi` generic TypeVar isolation) and #294 (`.pyi` fidelity).

use crate::common::TestProject;

#[test]
fn issue_290_pyi_generic_typevar_isolated_from_module_typevar()
{
    let proj = TestProject::new("i290_pyi_tv");
    proj.file("m.py", "class Box:\n    def __init__(self, v):\n        self.v = v\n    def get(self):\n        return self.v\n");
    proj.file("m.pyi", "from typing import Generic, TypeVar\nT = TypeVar('T')\nclass Box(Generic[T]):\n    v: T\n    def __init__(self, v: T) -> None: ...\n    def get(self) -> T: ...\n");
    let ok = proj.check_src("main.typy", "from m import Box\nconst b: Box[int] = Box[int](1)\nprint(b.get() + 1)\n");
    assert!(ok.diagnostics.is_empty(), "{:?}", ok.diagnostics);
    let bad = proj.check_src("bad.typy", "from m import Box\nconst b: Box[int] = Box[int](1)\nprint(b.get().upper())\n");
    assert!(bad.diagnostics.iter().any(|d| d.code == "TY204"), "{:?}", bad.diagnostics);
}

#[test]
fn issue_294_pyi_imports_nested_dataclass_exc_cond_and_final()
{
    let proj = TestProject::new("i294_pyi");
    proj.file("a.py", "class A:\n    v = 1\n");
    proj.file("a.pyi", "class A:\n    v: int\n");
    proj.file("b.py", "def f(x):\n    return x.v\n");
    proj.file("b.pyi", "from a import A\ndef f(x: A) -> int: ...\n");
    let bad_imp = proj.check_src("main_imp.typy", "from b import f\nprint(f('s'))\n");
    assert!(bad_imp.diagnostics.iter().any(|d| d.code == "TY204"), "{:?}", bad_imp.diagnostics);
    let ok_imp = proj.check_src("main_ok.typy", "from a import A\nfrom b import f\nprint(f(A()) + 1)\n");
    assert!(ok_imp.diagnostics.is_empty(), "{:?}", ok_imp.diagnostics);

    proj.file("dc.py", "from dataclasses import dataclass\n@dataclass\nclass P:\n    x: int\n@dataclass\nclass Q(P):\n    y: str\n");
    proj.file("dc.pyi", "from dataclasses import dataclass\n@dataclass\nclass P:\n    x: int\n@dataclass\nclass Q(P):\n    y: str\n");
    let bad_dc = proj.check_src("dc_bad.typy", "from dc import Q\nprint(Q('a').y)\n");
    assert!(!bad_dc.diagnostics.is_empty(), "expected dataclass arg error");
    let ok_dc = proj.check_src("dc_ok.typy", "from dc import Q\nprint(Q(1, 'a').y)\n");
    assert!(ok_dc.diagnostics.is_empty(), "{:?}", ok_dc.diagnostics);

    proj.file("ex.py", "class E(Exception):\n    pass\n");
    proj.file("ex.pyi", "class E(Exception): ...\n");
    let ok_ex = proj.check_src("ex_ok.typy", "from ex import E\nprint(E('x'))\n");
    assert!(ok_ex.diagnostics.is_empty(), "{:?}", ok_ex.diagnostics);

    proj.file("cv.py", "def f():\n    return 1\n");
    proj.file("cv.pyi", "import sys\nif sys.version_info.major == 2:\n    def f() -> str: ...\nelse:\n    def f() -> int: ...\n");
    let ok_cv = proj.check_src("cv_ok.typy", "from cv import f\nprint(f() + 1)\n");
    assert!(ok_cv.diagnostics.is_empty(), "{:?}", ok_cv.diagnostics);

    proj.file("pf.py", "def g():\n    return 1\n");
    proj.file("pf.pyi", "import sys\nif sys.platform.startswith('nonexistent_os'):\n    def g() -> str: ...\nelse:\n    def g() -> int: ...\n");
    let ok_pf = proj.check_src("pf_ok.typy", "from pf import g\nprint(g() + 1)\n");
    assert!(ok_pf.diagnostics.is_empty(), "{:?}", ok_pf.diagnostics);
    let bad_pf = proj.check_src("pf_bad.typy", "from pf import g\nprint(g().upper())\n");
    assert!(!bad_pf.diagnostics.is_empty(), "expected mismatch error for platform branch");

    proj.file("uk.py", "def h():\n    return 1\n");
    proj.file("uk.pyi", "UNKNOWN_FLAG: bool\nif UNKNOWN_FLAG:\n    def h() -> str: ...\nelse:\n    def h() -> int: ...\n");
    let bad_uk = proj.check_src("uk_bad.typy", "from uk import h\nprint(h().upper())\n");
    assert!(!bad_uk.diagnostics.is_empty(), "expected union/mismatch error for unknown branch");

    proj.file("fnm.py", "X = 1\n");
    proj.file("fnm.pyi", "from typing import Final\nX: Final = 1\n");
    let ok_fn = proj.check_src("fn_ok.typy", "from fnm import X\nprint(X + 1)\n");
    assert!(ok_fn.diagnostics.is_empty(), "{:?}", ok_fn.diagnostics);
}
