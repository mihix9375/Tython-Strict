//! Exact reproduction tests for GitHub issues `#241`–`#249`.

use std::fs;
use std::path::PathBuf;
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter().filter(|d| d.severity == Severity::Error).map(|d| d.code.to_string()).collect()
}

fn temp_dir(tag: &str) -> PathBuf
{
    let d = std::env::temp_dir().join(format!("tython_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn issue_241_sibling_from_init_partial_exports()
{
    let root = temp_dir("i241");
    fs::create_dir_all(root.join("pk6")).unwrap();
    fs::write(root.join("pk6/__init__.typy"), "V: int = 7\nfrom . import a\n").unwrap();
    fs::write(root.join("pk6/a.typy"), "from . import V\ndef g() -> int:\n    return V\n").unwrap();
    let src = "import pk6\nprint(pk6.a.g())\n";
    let main_p = root.join("x6.typy");
    fs::write(&main_p, src).unwrap();
    let mut loader = ModuleLoader::new(&[root.clone()]);
    let res = check_source_with_loader(src, &main_p.to_string_lossy(), &mut loader);
    let errs: Vec<_> = res.diagnostics.iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errs.is_empty(), "241: {errs:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn issue_242_pyi_reexports()
{
    let root = temp_dir("i242");
    fs::create_dir_all(root.join("fakepkg").join("linalg")).unwrap();
    fs::write(root.join("fakepkg/__init__.pyi"), "__all__ = [\"linalg\"]\n").unwrap();
    fs::write(root.join("fakepkg/linalg/_linalg.pyi"), "def norm(x: float) -> float: ...\n").unwrap();
    fs::write(root.join("fakepkg/linalg/__init__.pyi"), "from ._linalg import norm as norm\nfrom ._linalg import *\n__all__ = [\"norm\", \"extra\"]\n").unwrap();
    let src = "import fakepkg.linalg as la\nprint(la.norm(1.0))\nprint(la.extra)\n";
    let main_p = root.join("repro.typy");
    fs::write(&main_p, src).unwrap();
    let mut loader = ModuleLoader::new(&[root.clone()]);
    let res = check_source_with_loader(src, &main_p.to_string_lossy(), &mut loader);
    let errs: Vec<_> = res.diagnostics.iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errs.is_empty(), "242: {errs:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn issue_243_unhashable_classes()
{
    let c1 = "from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nclass P(E):\n    pass\nprint({P(1): 1})\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "class Eq:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __eq__(self, o: object) -> bool:\n        return isinstance(o, Eq) and o.v == self.v\nconst d: dict[Eq, int] = {Eq(1): 2}\nprint(d)\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass F:\n    xs: list[int]\nd: dict[F, int] = {F([1]): 1}\nprint(d)\n";
    assert!(err_codes(c3).contains(&"TY204".to_string()), "c3: {:?}", err_codes(c3));
}

#[test]
fn issue_244_transitive_frozen_dataclass()
{
    let src = "from dataclasses import dataclass\n@dataclass(frozen=True)\nclass A:\n    x: int\nclass B(A):\n    y: int = 0\n@dataclass\nclass C(B):\n    z: int = 0\n";
    assert!(err_codes(src).contains(&"TY204".to_string()), "244: {:?}", err_codes(src));
}

#[test]
fn issue_245_callable_instance_with_call()
{
    let src = "from typing import Callable\ndef f(g: Callable[[int], int]) -> int:\n    return g(2)\nclass C:\n    def __call__(self, x: int) -> int:\n        return x + 1\nprint(f(C()))\nprint(sorted([3,1,2], key=C()))\n";
    assert!(err_codes(src).is_empty(), "245: {:?}", err_codes(src));
}

#[test]
fn issue_246_open_shadowed_mode_param()
{
    let src = "import tempfile, os\np: str = os.path.join(tempfile.gettempdir(), \"tyq1.bin\")\nconst mode: str = \"r\"\ndef g(mode: str) -> None:\n    with open(p, mode) as f:\n        s: str = f.read()\n        print(s.upper())\n";
    assert!(err_codes(src).contains(&"TY204".to_string()), "246: {:?}", err_codes(src));
}

#[test]
fn issue_247_named_unicode_fspec_and_case()
{
    let c1 = "x: int = 3\nprint(f\"{x:\\N{NOT A NAME}>5}\")\n";
    assert!(err_codes(c1).contains(&"TY001".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "def f(s: str) -> int:\n    match s:\n        case \"\\N{BULLET}\":\n            return 1\n        case _:\n            return 0\nprint(f(\"\\u2022\"))\n";
    assert!(err_codes(c2).is_empty(), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_248_class_body_earlier_field()
{
    let src = "class A:\n    x: int = 5\n    y: int = x + 1\nprint(A.y)\n";
    assert!(err_codes(src).is_empty(), "248: {:?}", err_codes(src));
}

#[test]
fn issue_249_or_pattern_different_names()
{
    let src = "def f(x: object) -> int:\n    match x:\n        case int(a) | None:\n            return 5\n        case _:\n            return 0\nprint(f(1))\n";
    assert!(err_codes(src).contains(&"TY001".to_string()), "249: {:?}", err_codes(src));
}