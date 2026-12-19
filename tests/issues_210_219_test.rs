//! Reproduction regression tests for GitHub issues #210–#219.

mod common;

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};
use tython::analysis::checker::check_source;

fn tmp_dir(tag: &str) -> std::path::PathBuf
{
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("tython_210_219_{tag}_{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn test_issues_210_211_212_213()
{
    let s210 = concat!(
        "class It:\n    i: int\n    def __init__(self) -> None:\n        self.i = 0\n",
        "    def __iter__(self) -> It:\n        return self\n",
        "    def __next__(self) -> int:\n        self.i += 1\n        if self.i > 3:\n            raise StopIteration\n        return self.i\n",
        "const it = It()\nfor x in it:\n    print(x)\n",
    );
    assert_ok_run_no_ruff("iss210", s210, &["1", "2", "3"]);

    let s211 = concat!(
        "from dataclasses import dataclass, InitVar, KW_ONLY\n",
        "@dataclass\nclass A:\n    x: int\n    scale: InitVar[int] = 2\n    _: KW_ONLY\n    y: int = 0\n",
        "print(A(1))\n",
    );
    assert_ok_run_no_ruff("iss211", s211, &["A(x=1, y=0)"]);

    let s212 = concat!(
        "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "    @classmethod\n    def make(cls, x: T) -> Box[T]:\n        return cls(x)\n",
        "print(Box.make(2).v)\n",
    );
    assert_ok_run("iss212", s212, &["2"]);

    let s213 = "let Z: int = 1\ndef f() -> int:\n    for Z in range(2):\n        pass\n    return Z\nprint(f(), Z)\n";
    assert_ok_run_no_ruff("iss213", s213, &["1 1"]);
    assert!(codes("for i in range(0):\n    pass\nprint(i)\n").contains(&"TY202".to_string()));
}

#[test]
fn test_issues_214_215_imports()
{
    let py = std::env::current_dir().unwrap().join(".venv").join("Scripts").join("python.exe");
    let bin = env!("CARGO_BIN_EXE_tython");
    let d214 = tmp_dir("214");
    fs::create_dir_all(d214.join("pkg").join("sub")).unwrap();
    fs::write(d214.join("main.typy"), "import pkg.sub.other\nprint(pkg.sub.other.w())\n").unwrap();
    fs::write(d214.join("pkg").join("__init__.typy"), "").unwrap();
    fs::write(d214.join("pkg").join("sub").join("__init__.typy"), "").unwrap();
    fs::write(d214.join("pkg").join("sub").join("other.typy"), "def w() -> int:\n    return 5\n").unwrap();
    let run214 = Command::new(bin).args(["run", "main.typy"]).current_dir(&d214).env("TYTHON_PYTHON", &py).output().unwrap();
    assert!(run214.status.success(), "stderr: {}", String::from_utf8_lossy(&run214.stderr));
    assert_eq!(String::from_utf8_lossy(&run214.stdout).trim(), "5");
    let _ = fs::remove_dir_all(&d214);

    let r215_bad = check_source("import os.nonexistent\nprint(1)\n", "iss215.typy");
    assert!(r215_bad.diagnostics.iter().any(|d| d.code == "TY104"), "{:?}", r215_bad.diagnostics);
    let r215_ok = check_source("import os.path\nprint(os.path.basename(\"a/b\"))\n", "iss215_ok.typy");
    assert!(r215_ok.diagnostics.is_empty(), "{:?}", r215_ok.diagnostics);
}

#[test]
fn test_issues_216_217_218_219()
{
    let s216_bad = "class C:\n    def __contains__(self, x: int) -> bool:\n        return x > 0\nprint(\"a\" in C())\n";
    assert!(codes(s216_bad).contains(&"TY204".to_string()));
    let s216_ok = "class C:\n    def __contains__(self, x: int) -> bool:\n        return x > 0\nprint(1 in C(), 1 not in C())\n";
    assert_ok_run("iss216_ok", s216_ok, &["True False"]);

    let s217_bad1 = "from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, x=\"bad\"))\n";
    assert!(codes(s217_bad1).contains(&"TY204".to_string()));
    let s217_bad2 = "from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, zz=1))\n";
    assert!(codes(s217_bad2).contains(&"TY204".to_string()));
    let s217_ok = "from dataclasses import dataclass, replace\n@dataclass\nclass A:\n    x: int\nconst a: A = A(1)\nprint(replace(a, x=9).x)\n";
    assert_ok_run("iss217_ok", s217_ok, &["9"]);

    let s218_bad = "from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nprint({E(1): 1})\n";
    assert!(codes(s218_bad).contains(&"TY204".to_string()));
    let s218_set = "from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nprint({E(1)})\n";
    assert!(codes(s218_set).contains(&"TY204".to_string()));
    let s218_ok = "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass E:\n    x: int\n@dataclass(unsafe_hash=True)\nclass H:\n    x: int\nprint({E(1): 2}.get(E(1)), len({H(3)}))\n";
    assert_ok_run("iss218_ok", s218_ok, &["2 1"]);

    let s219_bad1 = "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\n@dataclass\nclass B(A):\n    y: int = 0\n";
    assert!(codes(s219_bad1).contains(&"TY204".to_string()));
    let s219_bad2 = "from dataclasses import dataclass\n@dataclass\nclass A:\n    x: int\n@dataclass(frozen=True)\nclass B(A):\n    y: int = 0\n";
    assert!(codes(s219_bad2).contains(&"TY204".to_string()));
    let s219_ok = "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\n@dataclass(frozen=True)\nclass B(A):\n    y: int = 0\nprint(B(1).x)\n";
    assert_ok_run("iss219_ok", s219_ok, &["1"]);
}
