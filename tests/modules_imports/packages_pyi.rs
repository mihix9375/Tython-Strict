//! Package, dotted import, relative import, and `.pyi` re-export regressions (#166, #171–#172, #175, #177, #198, #205–#206, #214–#215, #238, #240–#242).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, err_codes, run_tython_with_py, TempDir, TestProject};
use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

#[test]
fn test_issue_166_171_172_175_stdlib_and_pkg_submodule()
{
    let tmp = TempDir::new("iss166");
    tmp.write("pk/__init__.typy", "");
    tmp.write("pk/a.typy", "def af() -> int:\n    return 3\n");
    let c = tmp.write("c.typy", "from pk import a\nprint(a.af())\n");
    let out = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["run", c.to_str().unwrap()], &tmp.0, None);
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "3", "{}", String::from_utf8_lossy(&out.stderr));

    tmp.write("pk/b.typy", "from . import a\ndef bf() -> int:\n    return a.af()\n");
    let d = tmp.write("d.typy", "from pk.b import bf\nprint(bf())\n");
    let out2 = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["run", d.to_str().unwrap()], &tmp.0, None);
    assert!(out2.status.success() && String::from_utf8_lossy(&out2.stdout).trim() == "3", "{}", String::from_utf8_lossy(&out2.stderr));

    let s171 = "import threading\nconst sem = threading.Semaphore(2)\nwith sem:\n    print(\"ok\")\nconst cond = threading.Condition()\nwith cond:\n    cond.notify()\ndef noop() -> None:\n    pass\nconst t = threading.Timer(1.0, noop)\nprint(t.interval > 0.0)\n";
    assert_ok_run_no_ruff("iss171", s171, &["ok", "True"]);
    assert_ok_run("iss172", "import functools\n@functools.cache\ndef f(x: int) -> int:\n    return x\nprint(f(1))\nf.cache_clear()\nprint(f.cache_info().hits)\n", &["1", "0"]);
    assert_ok_run("iss102", "from functools import cache\n@cache\ndef f(x: int) -> int:\n    return x * 2\nprint(f(3))\n", &["6"]);
    assert_ok_run("iss175_a", "import os.path\nimport os\nprint(os.getcwd() != \"\", os.path.sep != \"\")\n", &["True True"]);
    assert_ok_run("iss175_b", "import os\nimport os.path\nprint(os.getcwd() != \"\", os.path.sep != \"\")\n", &["True True"]);
}

#[test]
fn test_issue_177_198_238_broken_pyi_and_try_import()
{
    let tmp = TempDir::new("177");
    let sp = tmp.path().join("fake_sp");
    tmp.write("fake_sp/fakepkg177/__init__.py", "VAL = 1\n");
    tmp.write("fake_sp/fakepkg177/__init__.pyi", "class X:\n    def denominator(self) -> L[1]: ...\n");
    let main_p = tmp.write("main.typy", "import fakepkg177\nprint(1)\n");
    let chk = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["check", main_p.to_str().unwrap()], tmp.path(), Some(&sp));
    assert!(chk.status.success(), "stderr: {}\nstdout: {}", String::from_utf8_lossy(&chk.stderr), String::from_utf8_lossy(&chk.stdout));

    assert_ok_run_no_ruff("iss198", "import sys\ntry:\n    import tomllib as T\nexcept ImportError:\n    import json as T\nif len(sys.argv) > 5:\n    class K:\n        v: int = 1\nelse:\n    class K:\n        v: int = 2\nprint(K.v, T is not None)\n", &["2 True"]);
    assert!(err_codes("try:\n    import tomllib as T\nexcept ImportError:\n    import json as T\nprint(T.loads(\"a=1\"))\n").is_empty());
}

#[test]
fn test_issues_205_206_214_215_relative_and_dotted_imports()
{
    let bin = env!("CARGO_BIN_EXE_tython");
    let t205 = TempDir::new("205");
    t205.write("main.typy", "import pkg\nprint(pkg.a.f())\n");
    t205.write("pkg/__init__.typy", "from . import a\n");
    t205.write("pkg/a.typy", "def f() -> int:\n    return 9\n");
    let r205 = run_tython_with_py(bin, &["run", "main.typy"], t205.path(), None);
    assert!(r205.status.success() && String::from_utf8_lossy(&r205.stdout).trim() == "9", "{}", String::from_utf8_lossy(&r205.stderr));

    let t206 = TempDir::new("206");
    t206.write("main.typy", "import a\nprint(a.fa())\n");
    t206.write("a.typy", "import b\nfrom . import b as b2\ndef fa() -> int:\n    return b.fb() + b2.fb()\n");
    t206.write("b.typy", "def fb() -> int:\n    return 1\n");
    let c206 = run_tython_with_py(bin, &["check", "main.typy"], t206.path(), None);
    let out206 = format!("{}{}", String::from_utf8_lossy(&c206.stdout), String::from_utf8_lossy(&c206.stderr));
    assert!(!c206.status.success() && out206.contains("TY104"), "unexpected output: {out206}");

    let t214 = TempDir::new("214");
    t214.write("main.typy", "import pkg.sub.other\nprint(pkg.sub.other.w())\n");
    t214.write("pkg/__init__.typy", "");
    t214.write("pkg/sub/__init__.typy", "");
    t214.write("pkg/sub/other.typy", "def w() -> int:\n    return 5\n");
    let r214 = run_tython_with_py(bin, &["run", "main.typy"], t214.path(), None);
    assert!(r214.status.success() && String::from_utf8_lossy(&r214.stdout).trim() == "5", "{}", String::from_utf8_lossy(&r214.stderr));

    assert!(check_source("import os.nonexistent\nprint(1)\n", "iss215.typy").diagnostics.iter().any(|d| d.code == "TY104"));
    assert!(check_source("import os.path\nprint(os.path.basename(\"a/b\"))\n", "iss215_ok.typy").diagnostics.is_empty());
}

#[test]
fn test_issues_240_241_242_mid_init_partial_exports_and_pyi_reexports()
{
    let p240 = TestProject::new("i240");
    p240.file("pk/__init__.typy", "def top() -> int:\n    return 1\nV: int = 5\n");
    p240.file("pk/sub/__init__.typy", "def helper() -> int:\n    return 2\n");
    p240.file("pk/sub/mod.typy", "def g() -> int:\n    return 3\n");
    p240.file("c1.typy", "import pk.sub.mod\nprint(pk.top(), pk.V, pk.sub.helper(), pk.sub.mod.g())\n");
    let r240 = p240.check("c1.typy");
    assert!(r240.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", r240.diagnostics);
    assert!(err_codes("import collections.abc\nimport os.path as p\nimport json.decoder\nprint(json.decoder.JSONDecodeError)\n").is_empty());

    let p241 = TestProject::new("i241");
    p241.file("pk6/__init__.typy", "V: int = 7\nfrom . import a\n");
    p241.file("pk6/a.typy", "from . import V\ndef g() -> int:\n    return V\n");
    p241.file("x6.typy", "import pk6\nprint(pk6.a.g())\n");
    let r241 = p241.check("x6.typy");
    assert!(r241.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", r241.diagnostics);

    let p242 = TestProject::new("i242");
    p242.file("fakepkg/__init__.pyi", "__all__ = [\"linalg\"]\n");
    p242.file("fakepkg/linalg/_linalg.pyi", "def norm(x: float) -> float: ...\n");
    p242.file("fakepkg/linalg/__init__.pyi", "from ._linalg import norm as norm\nfrom ._linalg import *\n__all__ = [\"norm\", \"extra\"]\n");
    p242.file("repro.typy", "import fakepkg.linalg as la\nprint(la.norm(1.0))\nprint(la.extra)\n");
    let r242 = p242.check("repro.typy");
    assert!(r242.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", r242.diagnostics);
}
