//! Reproduction and regression tests for Issues #164 through #175.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes, TempDir};
use std::process::Command;

#[test]
fn test_issue_164_sequence_and_mapping_annotations()
{
    let src = concat!(
        "from collections.abc import Sequence, Mapping\n",
        "def f(xs: Sequence[int], m: Mapping[str, int]) -> int:\n",
        "    return len(xs) + len(m)\n",
        "print(f([1], {\"a\": 1}))\n",
    );
    assert_ok_run("iss164", src, &["2"]);
}

#[test]
fn test_issue_165_unbound_str_methods()
{
    let src = concat!(
        "const xs: list[str] = [\"a\", \"B\"]\n",
        "print(sorted(xs, key=str.lower))\n",
        "print(list(map(str.upper, xs)))\n",
    );
    assert_ok_run("iss165", src, &["['a', 'B']", "['A', 'B']"]);
}

#[test]
fn test_issue_166_from_pkg_import_submodule()
{
    let tmp = TempDir::new("iss166");
    tmp.write("pk/__init__.typy", "");
    tmp.write("pk/a.typy", "def af() -> int:\n    return 3\n");
    let c = tmp.write("c.typy", "from pk import a\nprint(a.af())\n");
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["run"]).arg(&c).env("TYTHON_PYTHON", common::abs_python()).current_dir(&tmp.0).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "iss166 abs failed:\n{stderr}");
    assert_eq!(stdout.trim(), "3");

    tmp.write("pk/b.typy", "from . import a\ndef bf() -> int:\n    return a.af()\n");
    let d = tmp.write("d.typy", "from pk.b import bf\nprint(bf())\n");
    let out2 = Command::new(env!("CARGO_BIN_EXE_tython")).args(["run"]).arg(&d).env("TYTHON_PYTHON", common::abs_python()).current_dir(&tmp.0).output().unwrap();
    let stdout2 = String::from_utf8_lossy(&out2.stdout);
    let stderr2 = String::from_utf8_lossy(&out2.stderr);
    assert!(out2.status.success(), "iss166 rel failed:\n{stderr2}");
    assert_eq!(stdout2.trim(), "3");
}

#[test]
fn test_issue_167_dataclass_mutable_default()
{
    let l = "from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: list[int] = []\n";
    assert!(codes(l).contains(&"TY204".to_string()));
    let d = "from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: dict[str, int] = {}\n";
    assert!(codes(d).contains(&"TY204".to_string()));
    let s = "from dataclasses import dataclass\n@dataclass\nclass A:\n    xs: set[int] = set()\n";
    assert!(codes(s).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_168_inconsistent_c3_mro()
{
    let src = "class A:\n    pass\nclass B(A):\n    pass\nclass E(A, B):\n    pass\n";
    assert!(codes(src).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_169_self_ref_in_generic_base_arg()
{
    let src = concat!(
        "class Node[T]:\n",
        "    v: T\n",
        "    def __init__(self, v: T) -> None:\n",
        "        self.v = v\n",
        "class Sub(Node[Sub]):\n",
        "    pass\n",
    );
    assert!(codes(src).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_170_explicit_generic_class_instantiation()
{
    let src = concat!(
        "class Box[T]:\n",
        "    v: T\n",
        "    def __init__(self, v: T) -> None:\n",
        "        self.v = v\n",
        "const b = Box[int](3)\n",
        "print(b.v + 1)\n",
    );
    assert_ok_run("iss170", src, &["4"]);
}

#[test]
fn test_issue_171_threading_semaphore_condition_timer()
{
    let src = concat!(
        "import threading\n",
        "const sem = threading.Semaphore(2)\n",
        "with sem:\n",
        "    print(\"ok\")\n",
        "const cond = threading.Condition()\n",
        "with cond:\n",
        "    cond.notify()\n",
        "def noop() -> None:\n",
        "    pass\n",
        "const t = threading.Timer(1.0, noop)\n",
        "print(t.interval > 0.0)\n",
    );
    assert_ok_run_no_ruff("iss171", src, &["ok", "True"]);
}

#[test]
fn test_issue_172_functools_cache_wrapper_methods()
{
    let src = concat!(
        "import functools\n",
        "@functools.cache\n",
        "def f(x: int) -> int:\n",
        "    return x\n",
        "print(f(1))\n",
        "f.cache_clear()\n",
        "print(f.cache_info().hits)\n",
    );
    assert_ok_run("iss172", src, &["1", "0"]);
}

#[test]
fn test_issue_173_literal_none_and_bytes()
{
    let n_src = "from typing import Literal\nconst a: Literal[None, 1] = None\nprint(a)\n";
    assert_ok_run("iss173_none", n_src, &["None"]);
    let b_src = "from typing import Literal\nconst a: Literal[b\"x\"] = b\"x\"\nprint(a)\n";
    assert_ok_run_no_ruff("iss173_bytes", b_src, &["b'x'"]);
    assert!(codes("from typing import Literal\nconst a: Literal[b\"x\"] = b\"y\"\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_174_named_unicode_sequence_rejected()
{
    assert!(codes("print(len(\"\\N{LATIN SMALL LETTER A WITH MACRON AND GRAVE}\"))\n").contains(&"TY001".to_string()));
    assert!(codes("print(f\"\\N{LATIN SMALL LETTER A WITH MACRON AND GRAVE}\")\n").contains(&"TY001".to_string()));
    assert_ok_run("iss174_ok", "print(len(\"\\N{BULLET}\"))\n", &["1"]);
}

#[test]
fn test_issue_175_import_os_path_and_os_both_orders()
{
    let a = "import os.path\nimport os\nprint(os.getcwd() != \"\", os.path.sep != \"\")\n";
    assert_ok_run("iss175_a", a, &["True True"]);
    let b = "import os\nimport os.path\nprint(os.getcwd() != \"\", os.path.sep != \"\")\n";
    assert_ok_run("iss175_b", b, &["True True"]);
}
