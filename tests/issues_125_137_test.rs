//! Reproduction and regression tests for Issues #125 through #137.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes, TempDir};
use std::process::Command;

#[test]
fn test_issue_125_fstring_named_unicode()
{
    assert_ok_run_no_ruff("iss125", "print(f\"\\N{LATIN SMALL LETTER A}|\\N{SPACE}|\")\n", &["a| |"]);
}

#[test]
fn test_issue_126_run_abs_plus_nested_rel_import()
{
    let tmp = TempDir::new("iss126");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/helper.typy", "def bar() -> int:\n    return 1\n");
    tmp.write("pkg/sub/deep.typy", "from ..helper import bar\ndef baz() -> int:\n    return bar() + 1\n");
    let top = tmp.write("top.typy", "from pkg.helper import bar\nfrom pkg.sub.deep import baz\nprint(bar(), baz())\n");
    let bin = env!("CARGO_BIN_EXE_tython");
    let out = Command::new(bin).args(["run"]).arg(&top).env("TYTHON_PYTHON", common::abs_python()).current_dir(&tmp.0).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "iss126 failed:\nstdout: {stdout}\nstderr: {stderr}");
    assert_eq!(stdout.trim(), "1 2");
}

#[test]
fn test_issue_127_orderable_tuples_lists_bool_int()
{
    assert_ok_run("iss127_max", "print(max((1, 2), (3, 4)), max([1], [2]), max(True, 2))\n", &["(3, 4) [2] 2"]);
    assert_ok_run("iss127_sort", "print(sorted([(2, 1), (1, 3)]))\n", &["[(1, 3), (2, 1)]"]);
    assert_eq!(codes("print(max(\"a\", 2))\n"), vec!["TY204"]);
}

#[test]
fn test_issue_128_orderable_user_class_and_dataclass_order()
{
    let src = "class V:\n    n: int\n    def __init__(self, n: int) -> None:\n        self.n = n\n    def __lt__(self, o: V) -> bool:\n        return self.n < o.n\nprint(sorted([V(2), V(1)])[0].n, min(V(2), V(1)).n)\n";
    assert_ok_run_no_ruff("iss128_lt", src, &["1 1"]);
    let dc = "from dataclasses import dataclass\n@dataclass(order=True)\nclass P:\n    x: int\nprint(sorted([P(3), P(1)])[0].x, P(1) < P(2))\n";
    assert_ok_run_no_ruff("iss128_dc", dc, &["1 True"]);
}

#[test]
fn test_issue_129_generic_orderable_type_param()
{
    let src = "def mx[T](xs: list[T]) -> T:\n    return max(xs)\ndef st[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nprint(mx([1, 2]), st([\"b\", \"a\"]))\n";
    assert_ok_run("iss129", src, &["2 ['a', 'b']"]);
}

#[test]
fn test_issue_130_fresh_container_literals_generic_call()
{
    let src = concat!(
        "def first[T](xs: list[T], default: T) -> T:\n",
        "    return xs[0] if xs else default\n",
        "def merge[K, V](a: dict[K, V], b: dict[K, V]) -> dict[K, V]:\n",
        "    return {**a, **b}\n",
        "print(first([1], 2.5))\n",
        "print(merge({\"a\": 1}, {\"b\": 2.5}))\n",
    );
    assert_ok_run("iss130", src, &["1", "{'a': 1, 'b': 2.5}"]);
    let inv = concat!(
        "def cp[T](a: list[T], b: list[T]) -> list[T]:\n",
        "    return a\n",
        "const li: list[int] = [1]\n",
        "const lf: list[float] = [1.5]\n",
        "cp(li, lf)\n",
    );
    assert!(codes(inv).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_131_dataclass_kw_only()
{
    let src = concat!(
        "from dataclasses import dataclass, field\n",
        "@dataclass(kw_only=True)\n",
        "class A:\n",
        "    x: int = 0\n",
        "    y: int\n",
        "print(A(y=1))\n",
    );
    assert_ok_run_no_ruff("iss131", src, &["A(x=0, y=1)"]);
}

#[test]
fn test_issue_132_fstring_fmt_spec_eq()
{
    assert_ok_run("iss132_fill", "const x: int = 5\nprint(f\"[{x:=^9}]\")\n", &["[====5====]"]);
    assert_ok_run("iss132_align", "const x: int = 5\nprint(f\"[{x:=5}]\")\n", &["[    5]"]);
}

#[test]
fn test_issue_133_float_none_eq_int_narrowing()
{
    let src = concat!(
        "def f(x: float | None) -> float:\n",
        "    if x == 1:\n",
        "        return x\n",
        "    return 0.0\n",
        "print(f(1.0))\n",
    );
    assert_ok_run("iss133", src, &["1.0"]);
}

#[test]
fn test_issue_134_callable_instance_sorted_key()
{
    let src = concat!(
        "class C:\n",
        "    def __call__(self, x: int) -> int:\n",
        "        return -x\n",
        "const c: C = C()\n",
        "print(sorted([1, 3], key=c))\n",
    );
    assert_ok_run("iss134", src, &["[3, 1]"]);
}

#[test]
fn test_issue_135_early_call_via_method_comp_assert_raise_nested()
{
    let m = "class C:\n    def m(self) -> int:\n        return K\nprint(C().m())\nconst K: int = 5\n";
    assert!(codes(m).contains(&"TY202".to_string()));
    let comp = "def f() -> list[int]:\n    return [K for _ in range(1)]\nprint(f())\nconst K: int = 5\n";
    assert!(codes(comp).contains(&"TY202".to_string()));
    let asrt = "def f() -> int:\n    assert K > 0\n    return 1\nprint(f())\nconst K: int = 5\n";
    assert!(codes(asrt).contains(&"TY202".to_string()));
    let nested = "def f() -> int:\n    def g() -> int:\n        return K\n    return g()\nprint(f())\nconst K: int = 5\n";
    assert!(codes(nested).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_136_generic_method_box_u_not_box_t()
{
    let bad = concat!(
        "from collections.abc import Callable\n",
        "class Box[T]:\n",
        "    v: T\n",
        "    def __init__(self, v: T) -> None:\n",
        "        self.v = v\n",
        "    def map[U](self, f: Callable[[T], U]) -> Box[U]:\n",
        "        return Box(f(self.v))\n",
        "const b: Box[int] = Box(3)\n",
        "const c: Box[int] = b.map(str)\n",
        "print(c.v + 1)\n",
    );
    assert!(codes(bad).contains(&"TY204".to_string()));
    let ok = concat!(
        "from collections.abc import Callable\n",
        "class Box[T]:\n",
        "    v: T\n",
        "    def __init__(self, v: T) -> None:\n",
        "        self.v = v\n",
        "    def map[U](self, f: Callable[[T], U]) -> Box[U]:\n",
        "        return Box(f(self.v))\n",
        "const b: Box[int] = Box(3)\n",
        "const c: Box[str] = b.map(str)\n",
        "print(c.v + \"!\")\n",
    );
    assert_ok_run("iss136_ok", ok, &["3!"]);
}

#[test]
fn test_issue_137_binary_open_wb_rb()
{
    let src = concat!(
        "import os, tempfile\n",
        "const p: str = os.path.join(tempfile.gettempdir(), \"tyh_f07_reg.bin\")\n",
        "with open(p, \"wb\") as f:\n",
        "    f.write(b\"abc\")\n",
        "with open(p, \"rb\") as g:\n",
        "    const data: bytes = g.read()\n",
        "    print(data.decode())\n",
        "os.remove(p)\n",
    );
    assert_ok_run_no_ruff("iss137", src, &["abc"]);
    let bad = "with open(\"x.bin\", \"wb\") as f:\n    f.write(\"text\")\n";
    assert!(codes(bad).contains(&"TY204".to_string()));
}
