//! Codegen, boundary, build-safety, and dogfood F821 regressions (#6, #11, #60–#61, #70, #141).

use std::fs;
use std::process::Command;

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, find_python, ruff_check, TempDir, TestProject};
use tython::analysis::checker::check_source;
use tython::analysis::pyi_loader::load_pyi_symbols;
use tython::codegen::{emit_pyi, emit_python};
use tython::diagnostics::Severity;

const TYTHON: &str = env!("CARGO_BIN_EXE_tython");

#[test]
fn test_issue_06_keyword_and_non_ident_dict_keys()
{
    let src = "type K = {\"class\": int, \"def-x\": str, \"from\": int}\ndef f(k: K) -> int:\n    return k[\"class\"] + k[\"from\"]\nprint(f({\"class\": 1, \"def-x\": \"a\", \"from\": 2}))\n";
    let res = assert_ok_run("iss06", src, &["3"]);
    let tmp = TempDir::new("iss06_pyi");
    let pyi_p = tmp.write("k.pyi", &emit_pyi(&res));
    ruff_check(&pyi_p);
    let (_, env, diags) = load_pyi_symbols(&pyi_p);
    assert!(diags.is_empty() && env.contains_key("K"), "{diags:?}");
}

#[test]
fn test_issue_11_boundary_class_interface_and_list()
{
    let src = concat!(
        "class P:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n",
        "interface Greeter:\n    def greet(self, name: str) -> str:\n        ...\n",
        "class G:\n    def greet(self, name: str) -> str:\n        return name\n",
        "@boundary\ndef cls(p: P) -> int:\n    return p.x\n",
        "@boundary\ndef g(s: Greeter) -> int:\n    return len(s.greet(\"hi\"))\n",
        "@boundary\ndef ps(x: list[P]) -> int:\n    return len(x)\n",
        "print(cls(P(5)), g(G()), ps([P(1)]))\n",
    );
    let res = assert_ok_run("iss11", src, &["5 2 1"]);
    let tmp = TempDir::new("iss11_err");
    tmp.write("b_cls.py", &emit_python(&res, true));
    let (prog, pfx) = find_python();
    let check_bad = "import b_cls\nfor fn, arg in [(b_cls.g, 42), (b_cls.ps, [1, 2]), (b_cls.cls, 'str')]:\n    try:\n        fn(arg)\n        raise AssertionError(f'did not reject {fn.__name__}')\n    except TypeError:\n        pass\nprint('ALL_REJECTED')\n";
    let out = Command::new(prog).args(pfx).args(["-c", check_bad]).current_dir(&tmp.0).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ALL_REJECTED"));
}

#[test]
fn test_issue_60_61_build_collisions_and_overwrite_protection()
{
    let tmp = TempDir::new("iss60");
    let a = tmp.write("a/x.typy", "print(\"A\")\n");
    let b = tmp.write("b/x.typy", "print(\"B\")\n");
    let out_d = tmp.0.join("out");
    let col = Command::new(TYTHON).args(["build", a.parent().unwrap().to_str().unwrap(), b.parent().unwrap().to_str().unwrap(), "-o", out_d.to_str().unwrap()]).output().unwrap();
    assert_eq!(col.status.code(), Some(1));
    assert!(!out_d.join("x.py").exists());

    let app_ty = tmp.write("app.typy", "print(1)\n");
    let app_py = tmp.write("app.py", "# hand-written\n");
    assert_eq!(Command::new(TYTHON).args(["build", app_ty.to_str().unwrap()]).output().unwrap().status.code(), Some(1));
    assert_eq!(fs::read_to_string(&app_py).unwrap(), "# hand-written\n");
    assert!(Command::new(TYTHON).args(["build", app_ty.to_str().unwrap(), "--force"]).output().unwrap().status.success());
    assert!(Command::new(TYTHON).args(["build", app_ty.to_str().unwrap()]).output().unwrap().status.success());
}

#[test]
fn test_issue_70_141_boundary_tuple_and_empty_tuple_emit()
{
    assert_ok_run_no_ruff("iss70", "@boundary\ndef f(x: tuple[list[int]]) -> int:\n    return x[0][0]\nprint(f(([7],)))\n", &["7"]);
    assert!(!check_source("@boundary\ndef f(x: tuple[list[int]]) -> int:\n    return x[0][0]\nf(([1], [2]))\n", "iss70b.typy").diagnostics.is_empty());

    let tmp = TempDir::new("iss141");
    let src = "def g(x: tuple[()]) -> int:\n    return len(x)\nprint(g(()))\n";
    let f = tmp.write("repro.typy", src);
    let out = Command::new(TYTHON).args(["build"]).arg(&f).current_dir(&tmp.0).output().unwrap();
    assert!(out.status.success(), "build failed: {}", String::from_utf8_lossy(&out.stderr));
    assert!(fs::read_to_string(tmp.0.join("repro.py")).unwrap().contains("x: tuple[()]"));
    assert_ok_run("iss141_run", src, &["0"]);
}

#[test]
fn codegen_avoids_unimported_inferred_types()
{
    let proj = TestProject::new("dogfood_f821");
    proj.file("models.typy", concat!(
        "from dataclasses import dataclass\n",
        "@dataclass(frozen=True)\nclass Lit:\n    v: int\n",
        "@dataclass(frozen=True)\nclass Text:\n    s: str\n",
        "type Node = Lit | Text\n",
        "class Hidden:\n    n: int\n    def __init__(self, n: int) -> None:\n        self.n = n\n",
        "class Holder:\n    public node: Node | None\n    public hidden: Hidden | None\n",
        "    def __init__(self, node: Node | None, hidden: Hidden | None) -> None:\n        self.node = node\n        self.hidden = hidden\n",
    ));
    let app_src = "from models import Holder, Node\ndef run(h: Holder) -> int:\n    const n = h.node\n    const hd = h.hidden\n    if hd is not None:\n        return hd.n\n    if n is None:\n        return 0\n    return 1\n";
    proj.file("app.typy", app_src);
    let res = proj.check("app.typy");
    assert!(res.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", res.diagnostics);
    let py = emit_python(&res, false);
    assert!(py.contains("n: Final[Node | None] = h.node") && py.contains("hd: Final = h.hidden"));
    assert!(!py.contains("Hidden") && !py.contains("Lit") && !py.contains("Text"));
}
