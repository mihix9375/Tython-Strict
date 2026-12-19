//! Reproduction and regression tests for Issues #138 through #150.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes, TempDir};
use std::process::Command;

#[test]
fn test_issue_138_print_file_supports_write()
{
    assert!(codes("print(\"a\", file=\"out.txt\")\nprint(\"b\", file=3)\n").iter().filter(|c| *c == "TY204").count() >= 2);
    assert_ok_run("iss138_ok", "import sys\nprint(\"hi\", file=sys.stdout)\nprint(\"ok\", file=None)\n", &["hi", "ok"]);
}

#[test]
fn test_issue_139_site_packages_import_no_ty104()
{
    let tmp = TempDir::new("iss139");
    let py = common::find_python();
    let has_te = Command::new(&py.0).args(&py.1).args(["-c", "import typing_extensions"]).output().is_ok_and(|o| o.status.success());
    if !has_te { return; }
    let f = tmp.write("repro.typy", "import typing_extensions\nprint(1)\n");
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["check"]).arg(&f).env("TYTHON_PYTHON", common::abs_python()).current_dir(&tmp.0).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && !stderr.contains("TY104"), "iss139 unexpected warning: {stderr}");
}

#[test]
fn test_issue_140_while_for_else_both_return()
{
    let w = "def f(c: bool) -> int:\n    while c:\n        return 1\n    else:\n        return 2\nprint(f(False))\n";
    assert_ok_run_no_ruff("iss140_w", w, &["2"]);
    let fr = "def f() -> int:\n    for _ in range(3):\n        return 1\n    else:\n        return 2\nprint(f())\n";
    assert_ok_run_no_ruff("iss140_f", fr, &["1"]);
}

#[test]
fn test_issue_141_empty_tuple_annotation_emitted()
{
    let tmp = TempDir::new("iss141");
    let src = "def g(x: tuple[()]) -> int:\n    return len(x)\nprint(g(()))\n";
    let f = tmp.write("repro.typy", src);
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["build"]).arg(&f).current_dir(&tmp.0).output().unwrap();
    assert!(out.status.success(), "build failed: {}", String::from_utf8_lossy(&out.stderr));
    let emitted = std::fs::read_to_string(tmp.0.join("repro.py")).unwrap();
    assert!(emitted.contains("x: tuple[()]"), "iss141 bad emit:\n{emitted}");
    assert_ok_run("iss141_run", src, &["0"]);
}

#[test]
fn test_issue_142_user_decorator_on_method_non_callable()
{
    let src = concat!(
        "def d(fn: unknown) -> int:\n",
        "    return 1\n",
        "class K:\n",
        "    @d\n",
        "    def m(self) -> str:\n",
        "        return \"a\"\n",
        "const k: K = K()\n",
        "const s: str = k.m()\n",
        "print(s)\n",
    );
    assert!(codes(src).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_143_redeclared_subclass_field_with_super_init()
{
    let src = concat!(
        "class A:\n",
        "    public x: int\n",
        "    def __init__(self) -> None:\n",
        "        self.x = 1\n",
        "class B(A):\n",
        "    public x: int\n",
        "    def __init__(self) -> None:\n",
        "        super().__init__()\n",
        "print(B().x)\n",
    );
    assert_ok_run("iss143", src, &["1"]);
}

#[test]
fn test_issue_144_match_case_int_capture_excludes_bool()
{
    let src = concat!(
        "def f(x: unknown) -> int:\n",
        "    match x:\n",
        "        case int(y):\n",
        "            return y\n",
        "        case _:\n",
        "            return 0\n",
        "print(f(True), f(7))\n",
    );
    assert_ok_run("iss144", src, &["0 7"]);
}

#[test]
fn test_issue_145_method_calling_later_function()
{
    let src = concat!(
        "class K:\n",
        "    def m(self) -> int:\n",
        "        return helper()\n",
        "print(K().m())\n",
        "def helper() -> int:\n",
        "    return 2\n",
    );
    assert!(codes(src).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_146_dict_pop_in_comprehension_invalidates_narrowing()
{
    let src = concat!(
        "let f: dict[str, int] = {\"a\": 1}\n",
        "if \"a\" in f:\n",
        "    const k: list[int] = [f.pop(\"a\", 0) for _ in range(1)]\n",
        "    print(f[\"a\"])\n",
    );
    assert!(codes(src).contains(&"TY207".to_string()));
}

#[test]
fn test_issue_147_return_inside_loop_in_init()
{
    let w = concat!(
        "class C:\n",
        "    x: int\n",
        "    y: int\n",
        "    def __init__(self, n: int) -> None:\n",
        "        self.x = 1\n",
        "        while n > 0:\n",
        "            if n == 3:\n",
        "                return\n",
        "            n -= 1\n",
        "        self.y = 2\n",
    );
    assert!(codes(w).contains(&"TY204".to_string()));
    let f = concat!(
        "class C:\n",
        "    x: int\n",
        "    y: int\n",
        "    def __init__(self, xs: list[int]) -> None:\n",
        "        self.x = 1\n",
        "        for n in xs:\n",
        "            if n == 3:\n",
        "                return\n",
        "        self.y = 2\n",
    );
    assert!(codes(f).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_148_super_inside_lambda_rejected()
{
    let src = concat!(
        "class A:\n",
        "    def f(self) -> int:\n",
        "        return 1\n",
        "class B(A):\n",
        "    def m(self) -> int:\n",
        "        return (lambda: super().f())()\n",
    );
    assert!(codes(src).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_149_box_t_method_param()
{
    let src = concat!(
        "class Box[T]:\n",
        "    v: T\n",
        "    def __init__(self, v: T) -> None:\n",
        "        self.v = v\n",
        "    def other(self, o: Box[T]) -> Box[T]:\n",
        "        return o\n",
        "print(Box(1).other(Box(2)).v)\n",
    );
    assert_ok_run("iss149", src, &["2"]);
}

#[test]
fn test_issue_150_mix_relative_and_sibling_absolute_import()
{
    let tmp = TempDir::new("iss150");
    tmp.write("other.typy", "def f() -> int:\n    return 5\n");
    let main = tmp.write("main3.typy", "from .other import f\nimport other\nprint(other.f() == f())\n");
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["run"]).arg(&main).env("TYTHON_PYTHON", common::abs_python()).current_dir(&tmp.0).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "iss150 failed:\nstdout: {stdout}\nstderr: {stderr}");
    assert_eq!(stdout.trim(), "True");
}
