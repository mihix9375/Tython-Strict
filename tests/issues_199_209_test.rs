//! Reproduction regression tests for GitHub issues #199–#209.

mod common;

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};

fn tmp_dir(tag: &str) -> std::path::PathBuf
{
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("tython_199_209_{tag}_{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn test_issues_199_200_201_202()
{
    let s199 = concat!(
        "class N:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n",
        "    def __iadd__(self, o: int) -> N:\n        return N(self.v + o)\n",
        "class A:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n",
        "    def __add__(self, o: A) -> A:\n        return A(self.v + o.v)\n",
        "    def __radd__(self, o: int) -> A:\n        return A(self.v + o)\n",
        "    def __abs__(self) -> int:\n        return abs(self.v)\n",
        "let n: N = N(3)\nn += 5\nprint(n.v, sum([A(1), A(2)]).v, abs(A(-4)))\n",
    );
    assert_ok_run_no_ruff("iss199", s199, &["8 3 4"]);

    let s200 = "const ys: list[int] = [1, 2, 8]\nconst fs: list[float] = [1.0, 2.5]\nprint(list(map(int.bit_length, ys)), list(map(float.is_integer, fs)), list(map(int.__abs__, [-1])))\n";
    assert_ok_run_no_ruff("iss200", s200, &["[1, 2, 4] [True, False] [1]"]);

    let s201_a = "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: list[int] = field(default=[])\n";
    assert!(codes(s201_a).contains(&"TY204".to_string()));
    let s201_b = "from dataclasses import dataclass, field\n@dataclass\nclass B:\n    n: int = 0\n@dataclass\nclass A:\n    b: B = B()\n";
    assert!(codes(s201_b).contains(&"TY204".to_string()));

    let s202_bad = "class A:\n    pass\nclass B(A):\n    pass\nclass K(object, B):\n    pass\n";
    assert!(codes(s202_bad).contains(&"TY204".to_string()));
    let s202_ok = "class A:\n    pass\nclass B(A):\n    pass\nclass K(B, object):\n    pass\nprint(type(K()).__name__)\n";
    assert_ok_run_no_ruff("iss202_ok", s202_ok, &["K"]);
}

#[test]
fn test_issues_203_204_207_208_209()
{
    let s203 = concat!(
        "from collections.abc import Sequence\ndef first[T](xs: Sequence[T]) -> T:\n    return xs[0]\n",
        "def g(s: Sequence[int]) -> int:\n    match s:\n        case [a, b]:\n            return a + b\n        case _:\n            return 0\n",
        "const t: tuple[int, int] = (1, 2)\nprint(first(t) + 1, first(\"ab\").upper(), first(range(2)) + 1, g([1, 2]), g((3, 4)))\n",
    );
    assert_ok_run_no_ruff("iss203", s203, &["2 A 1 3 7"]);

    let s204 = concat!(
        "from typing import Literal\ndef g(x: Literal[b\"a\", b\"b\"]) -> str:\n    match x:\n",
        "        case b\"a\":\n            return \"a\"\n        case b\"b\":\n            return \"b\"\nprint(g(b\"a\"))\n",
    );
    assert_ok_run("iss204", s204, &["a"]);

    let s207_p = "def rd(mode: str) -> None:\n    with open(\"o.bin\", mode) as f:\n        const s: str = f.read()\n        print(s.upper())\n";
    assert!(codes(s207_p).contains(&"TY204".to_string()));
    let s207_c = "const mode = \"rb\"\nwith open(\"o.bin\", mode) as f:\n    const s: str = f.read()\n    print(s.upper())\n";
    assert!(codes(s207_c).contains(&"TY204".to_string()));
    let s207_ok = "const mode = \"r\"\ndef rd() -> str:\n    with open(\"o.txt\", mode) as f:\n        const s: str = f.read()\n        return s\nprint(callable(rd))\n";
    assert_ok_run_no_ruff("iss207_ok", s207_ok, &["True"]);

    let s208_seq = "def f(x: tuple[object]) -> int:\n    match x:\n        case (int(a),):\n            return a\n        case _:\n            return 0\nprint(f((True,)))\n";
    assert_ok_run_no_ruff("iss208_seq", s208_seq, &["0"]);
    let s208_map = "def f(x: dict[str, object]) -> int:\n    match x:\n        case {\"k\": int(a)}:\n            return a\n        case _:\n            return 0\nprint(f({\"k\": True}))\n";
    assert_ok_run_no_ruff("iss208_map", s208_map, &["0"]);

    let s209 = "from dataclasses import dataclass\n@dataclass\nclass Foo:\n    v: int\ndef use(x: Foo) -> int:\n    return x.v\nlet q = Foo(1)\ndef mk() -> Foo:\n    return Foo(1)\nlet a: Foo = mk()\nprint(use(Foo(1)), use(q), a.v)\n";
    assert_ok_run("iss209", s209, &["1 1 1"]);
}

#[test]
fn test_issues_205_206_relative_imports()
{
    let py = std::env::current_dir().unwrap().join(".venv").join("Scripts").join("python.exe");
    let bin = env!("CARGO_BIN_EXE_tython");

    let d205 = tmp_dir("205");
    fs::create_dir_all(d205.join("pkg")).unwrap();
    fs::write(d205.join("main.typy"), "import pkg\nprint(pkg.a.f())\n").unwrap();
    fs::write(d205.join("pkg").join("__init__.typy"), "from . import a\n").unwrap();
    fs::write(d205.join("pkg").join("a.typy"), "def f() -> int:\n    return 9\n").unwrap();
    let run205 = Command::new(bin).args(["run", "main.typy"]).current_dir(&d205).env("TYTHON_PYTHON", &py).output().unwrap();
    assert!(run205.status.success(), "stderr: {}", String::from_utf8_lossy(&run205.stderr));
    assert_eq!(String::from_utf8_lossy(&run205.stdout).trim(), "9");
    let _ = fs::remove_dir_all(&d205);

    let d206 = tmp_dir("206");
    fs::write(d206.join("main.typy"), "import a\nprint(a.fa())\n").unwrap();
    fs::write(d206.join("a.typy"), "import b\nfrom . import b as b2\ndef fa() -> int:\n    return b.fb() + b2.fb()\n").unwrap();
    fs::write(d206.join("b.typy"), "def fb() -> int:\n    return 1\n").unwrap();
    let chk206 = Command::new(bin).args(["check", "main.typy"]).current_dir(&d206).env("TYTHON_PYTHON", &py).output().unwrap();
    assert!(!chk206.status.success(), "expected TY104 error for #206");
    let out206 = format!("{}{}", String::from_utf8_lossy(&chk206.stdout), String::from_utf8_lossy(&chk206.stderr));
    assert!(out206.contains("TY104"), "unexpected output: {out206}");
    let _ = fs::remove_dir_all(&d206);
}
