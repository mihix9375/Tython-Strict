//! Reproduction regression tests for GitHub issues #177–#187.

mod common;

use std::fs;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};
use tython::analysis::checker::check_source;

fn tmp_dir(tag: &str) -> std::path::PathBuf
{
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("tython_177_187_{tag}_{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn test_issue_177_broken_third_party_pyi()
{
    let d = tmp_dir("177");
    let sp = d.join("fake_sp");
    let pkg = sp.join("fakepkg177");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("__init__.py"), "VAL = 1\n").unwrap();
    fs::write(pkg.join("__init__.pyi"), "class X:\n    def denominator(self) -> L[1]: ...\n").unwrap();
    let main_p = d.join("main.typy");
    fs::write(&main_p, "import fakepkg177\nprint(1)\n").unwrap();
    let py = std::env::current_dir().unwrap().join(".venv").join("Scripts").join("python.exe");
    let bin = env!("CARGO_BIN_EXE_tython");
    let chk = Command::new(bin).args(["check", main_p.to_str().unwrap()]).env("PYTHONPATH", &sp).env("TYTHON_PYTHON", &py).output().unwrap();
    assert!(chk.status.success(), "stderr: {}\nstdout: {}", String::from_utf8_lossy(&chk.stderr), String::from_utf8_lossy(&chk.stdout));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn test_issue_178_batched_unicode_names()
{
    let names = [
        "BOX DRAWINGS LIGHT HORIZONTAL", "BOX DRAWINGS HEAVY HORIZONTAL", "BOX DRAWINGS LIGHT VERTICAL",
        "BOX DRAWINGS HEAVY VERTICAL", "BOX DRAWINGS LIGHT TRIPLE DASH HORIZONTAL", "BOX DRAWINGS HEAVY TRIPLE DASH HORIZONTAL",
        "BOX DRAWINGS LIGHT TRIPLE DASH VERTICAL", "BOX DRAWINGS HEAVY TRIPLE DASH VERTICAL", "BOX DRAWINGS LIGHT QUADRUPLE DASH HORIZONTAL",
        "BOX DRAWINGS HEAVY QUADRUPLE DASH HORIZONTAL", "BOX DRAWINGS LIGHT QUADRUPLE DASH VERTICAL", "BOX DRAWINGS HEAVY QUADRUPLE DASH VERTICAL",
        "BOX DRAWINGS LIGHT DOWN AND RIGHT", "BOX DRAWINGS DOWN LIGHT AND RIGHT HEAVY", "BOX DRAWINGS DOWN HEAVY AND RIGHT LIGHT",
        "BOX DRAWINGS HEAVY DOWN AND RIGHT", "BOX DRAWINGS LIGHT DOWN AND LEFT", "BOX DRAWINGS DOWN LIGHT AND LEFT HEAVY",
        "BOX DRAWINGS DOWN HEAVY AND LEFT LIGHT", "BOX DRAWINGS HEAVY DOWN AND LEFT",
    ];
    let lit: String = names.iter().map(|n| format!("\\N{{{n}}}")).collect();
    let src = format!("const s: str = \"{lit}\"\nprint(len(s))\n");
    let t0 = Instant::now();
    let res = check_source(&src, "iss178.typy");
    let elapsed = t0.elapsed();
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert!(elapsed.as_secs_f64() < 3.0, "too slow: {elapsed:?}");
    assert_ok_run("iss178", &src, &["20"]);
}

#[test]
fn test_issues_179_180_181()
{
    let s179 = concat!(
        "from dataclasses import dataclass, field\n",
        "@dataclass(kw_only=True)\nclass A:\n    y: int = field(kw_only=False)\n    z: int\n",
        "print(A(1, z=3))\n",
    );
    assert_ok_run("iss179", s179, &["A(y=1, z=3)"]);

    let s180_bad1 = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nclass N:\n    pass\nprint(srt([N(), N()]))\n";
    assert!(codes(s180_bad1).contains(&"TY204".to_string()));
    let s180_bad2 = "def m[T](a: T, b: T) -> T:\n    return max(a, b)\nclass N:\n    pass\nprint(m(N(), N()))\n";
    assert!(codes(s180_bad2).contains(&"TY204".to_string()));
    let s180_bad3 = "def srt[T](xs: list[T]) -> None:\n    xs.sort()\nclass N:\n    pass\nsrt([N(), N()])\n";
    assert!(codes(s180_bad3).contains(&"TY204".to_string()));
    let s180_ok = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef m[T](a: T, b: T) -> T:\n    return max(a, b)\nprint(srt([3, 1, 2])[0], m(1, 2))\n";
    assert_ok_run("iss180_ok", s180_ok, &["1 2"]);

    let s181_bad = "from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int | None\nprint(sorted([A(1), A(None)]))\n";
    assert!(codes(s181_bad).contains(&"TY204".to_string()));
    let s181_ok = "from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int\nprint(sorted([A(2), A(1)])[0].x)\n";
    assert_ok_run_no_ruff("iss181_ok", s181_ok, &["1"]);
}

#[test]
fn test_issues_182_183_184_185_186_187()
{
    let s182_bad = "class Key:\n    def __call__(self, s: str, extra: int) -> int:\n        return len(s)\nprint(sorted([\"a\", \"bb\"], key=Key()))\n";
    assert!(codes(s182_bad).contains(&"TY204".to_string()));
    let s182_bad2 = "def k(s: str, extra: int) -> int:\n    return len(s)\nprint(sorted([\"a\", \"bb\"], key=k))\n";
    assert!(codes(s182_bad2).contains(&"TY204".to_string()));
    let s182_ok = "class Key:\n    def __call__(self, s: str) -> int:\n        return len(s)\nprint(sorted([\"bb\", \"a\"], key=Key())[0])\n";
    assert_ok_run_no_ruff("iss182_ok", s182_ok, &["a"]);

    let s183_bad = "class B:\n    def __len__(self) -> str:\n        return \"3\"\nprint(len(B()))\n";
    assert!(codes(s183_bad).contains(&"TY204".to_string()));
    let s183_bad2 = "class B:\n    def __len__(self, extra: int) -> int:\n        return extra\nprint(len(B()))\n";
    assert!(codes(s183_bad2).contains(&"TY204".to_string()));

    let s184 = concat!(
        "def f(xs: list[int], ys: list[int]) -> int:\n",
        "    for i in xs:\n        for j in ys:\n            pass\n        else:\n            break\n",
        "    else:\n        return 0\nprint(f([1], [2]))\n",
    );
    assert!(codes(s184).contains(&"TY208".to_string()));

    let s185_bad = "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = field(init=False)\nprint(A())\n";
    assert!(codes(s185_bad).contains(&"TY204".to_string()));
    let s185_ok = "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = field(init=False)\n    def __post_init__(self) -> None:\n        self.x = 7\nprint(A().x)\n";
    assert_ok_run_no_ruff("iss185_ok", s185_ok, &["7"]);

    let s186 = "const xs: list[int] = [1, 2]\nprint(sorted(xs, key=str.lower))\n";
    assert!(codes(s186).contains(&"TY204".to_string()));
    let s186_named = "def k(s: str) -> int:\n    return len(s)\nconst xs: list[int] = [1, 2]\nprint(sorted(xs, key=k))\n";
    assert!(codes(s186_named).contains(&"TY204".to_string()));

    let s187_p = "class A:\n    def m(self) -> int:\n        return W()\ndef run(a: A) -> int:\n    return a.m()\nprint(run(A()))\ndef W() -> int:\n    return 2\n";
    assert!(codes(s187_p).contains(&"TY202".to_string()));
    let s187_inh = "class A:\n    def m(self) -> int:\n        return W()\nclass B(A):\n    def n(self) -> int:\n        return self.m()\nlet b: B = B()\nprint(b.n())\ndef W() -> int:\n    return 2\n";
    assert!(codes(s187_inh).contains(&"TY202".to_string()));
    let s187_sup = "class A:\n    def m(self) -> int:\n        return W()\nclass B(A):\n    def m(self) -> int:\n        return super().m() + 1\nprint(B().m())\ndef W() -> int:\n    return 2\n";
    assert!(codes(s187_sup).contains(&"TY202".to_string()));
}
