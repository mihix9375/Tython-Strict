//! Regression tests for GitHub issues #109–#123.

mod common;

use std::process::Command;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes, TempDir};
use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

#[test]
fn test_issue_109_110_111_112_113_114_match_inherit_dec_octal_class_body()
{
    let m109 = concat!(
        "def f(x: unknown) -> str:\n    match x:\n",
        "        case int():\n            return \"int\"\n",
        "        case bool():\n            return \"bool\"\n",
        "        case _:\n            return \"other\"\n",
        "print(f(True), f(1))\n",
    );
    assert_ok_run("iss109", m109, &["bool int"]);

    let i110 = "class A:\n    def m(self) -> int:\n        return 1\nclass B(A):\n    m: int\n    def __init__(self) -> None:\n        self.m = 2\n";
    assert!(codes(i110).contains(&"TY204".to_string()));

    let m111 = "type P = {\"x\": int}\nconst v: unknown = 1\nmatch v:\n    case P():\n        pass\n";
    assert!(codes(m111).contains(&"TY204".to_string()));

    let d112 = concat!(
        "from typing import Callable\n",
        "def wrap[S](fn: Callable[[S, int], int]) -> Callable[[S, int], str]:\n",
        "    def inner(self: S, x: int) -> str:\n        return str(fn(self, x))\n    return inner\n",
        "class C:\n    @wrap\n    def m(self, x: int) -> int:\n        return x\n",
        "const s: str = C().m(5)\nprint(s)\n",
    );
    assert_ok_run_no_ruff("iss112", d112, &["5"]);

    assert_ok_run_no_ruff("iss113", "print(ord(\"\\400\"))\n", &["256"]);
    assert!(codes("class C:\n    break\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_115_116_117_118_stdlib_try_items_and_lambda()
{
    let s115 = "import threading\nconst lk = threading.Lock()\nlk.acquire()\nlk.release()\nprint(\"ok\")\n";
    assert_ok_run_no_ruff("iss115", s115, &["ok"]);

    let s116 = concat!(
        "def f(x: int | None) -> int:\n    try:\n        x = 1\n    except ValueError:\n        x = 2\n    return x\n",
        "print(f(None))\n",
    );
    assert_ok_run("iss116", s116, &["1"]);

    let s117 = "const d: dict[str, int] = {\"a\": 1, \"b\": 2}\nfor k, v in d.items():\n    print(k, d[k], v)\n";
    assert_ok_run_no_ruff("iss117", s117, &["a 1 1"]);

    let s118 = "const xs = sorted([3, 1, 2], key=lambda x: -x)\nprint(xs[0])\n";
    assert_ok_run("iss118", s118, &["3"]);
}

#[test]
fn test_issue_119_120_121_122_rel_run_warnings_msgs_and_syntax()
{
    let tmp = TempDir::new("iss119");
    tmp.write("helper.typy", "def greet() -> str:\n    return \"hi\"\n");
    let main_p = tmp.write("main.typy", "from .helper import greet\nprint(greet())\n");
    let out = Command::new(env!("CARGO_BIN_EXE_tython"))
        .args(["run", main_p.to_str().unwrap()])
        .output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("hi"));

    let warn_res = check_source("import nosuchmod_tython_test_120\n", "w120.typy");
    assert!(warn_res.diagnostics.iter().any(|d| d.code == "TY104" && d.severity == Severity::Warning));
    assert!(warn_res.diagnostics.iter().all(|d| d.severity != Severity::Error));
    let wp = tmp.write("w120.typy", "import nosuchmod_tython_test_120\n");
    let wout = Command::new(env!("CARGO_BIN_EXE_tython")).args(["check", wp.to_str().unwrap()]).output().unwrap();
    assert!(wout.status.success(), "stderr: {}", String::from_utf8_lossy(&wout.stderr));

    let s121 = check_source("def f() -> int:\n    let x: int\n    return x\n", "m121.typy");
    assert!(s121.diagnostics.iter().any(|d| d.code == "TY202" && d.message == "Variable 'x' may be unbound"));

    assert_ok_run_no_ruff("iss122_semi", "const a: int = 1; const b: int = 2\nprint(a, b)\n", &["1 2"]);
    assert_ok_run_no_ruff("iss122_star", "const xs: list[int] = [1, 2, 3]\nlet h: int = 0\nlet r: list[int] = []\nh, *r = xs\nprint(h, r)\n", &["1 [2, 3]"]);
    assert_ok_run_no_ruff("iss122_type", "print(type(1).__name__)\n", &["int"]);
    assert!(codes("const z = 1.5j\n").contains(&"TY001".to_string()));
    assert!(codes("def g() -> int:\n    yield 1\n").contains(&"TY001".to_string()));
    assert!(codes("def g() -> int:\n    yield from [1]\n").contains(&"TY001".to_string()));
    assert!(codes("type(\"X\", (), {})\n").contains(&"TY301".to_string()));
}
