//! Regression tests for #272 (error-type poisoning, same-name class disambiguation, nullable attr hints).

use std::process::Command;

use crate::common::{TempDir, TestProject};
use tython::analysis::checker::check_source;

const TYTHON: &str = env!("CARGO_BIN_EXE_tython");

#[test]
fn issue_272_unknown_type_and_missing_import_poison_cascades()
{
    let cases = [
        ("param", "def f(a: Foo) -> int:\n    return a.x + 1\n", vec!["TY102"]),
        ("ret", "def f() -> Foo:\n    return 1\n", vec!["TY102"]),
        ("field", "class C:\n    public x: Foo\n    def __init__(self, x: Foo) -> None:\n        self.x = x\n    def g(self) -> int:\n        return self.x.y + 1\n", vec!["TY102", "TY102"]),
        ("unann_param", "def f(x) -> int:\n    return x + 1\n", vec!["TY201"]),
    ];
    for (name, src, exp) in cases
    {
        let ds = check_source(src, "r2.typy").diagnostics;
        let codes: Vec<&str> = ds.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, exp, "{name}: {ds:?}");
    }

    let proj = TestProject::new("i272_imp");
    proj.file("lib.typy", "class Ok:\n    public v: int = 1\n");
    let nope = proj.check_src("n.typy", "import lib\ndef f(a: lib.Nope) -> int:\n    return a.x + 1\n");
    let n_codes: Vec<&str> = nope.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(n_codes, vec!["TY102"], "{:?}", nope.diagnostics);

    let miss = proj.check_src("m.typy", "from lib import Missing\ndef f(a: Missing) -> int:\n    return a.x + 1\nconst y: int = Missing()\n");
    let m_codes: Vec<&str> = miss.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(m_codes, vec!["TY104"], "{:?}", miss.diagnostics);

    let ext = check_source("from ext_untyped_pkg_xyz import load\nconst x = load()\n", "e.typy").diagnostics;
    assert!(ext.iter().any(|d| d.code == "TY205"), "{ext:?}");
}

#[test]
fn issue_272_same_name_class_disambiguation()
{
    let proj = TestProject::new("i272_same");
    proj.file("lib.typy", "class A:\n    public v: int = 1\n");
    let r3 = proj.check_src("r3.typy", concat!(
        "import lib\n",
        "class A:\n    pass\n",
        "def f(a: lib.A) -> int:\n    return a.v\n",
        "print(f(A()))\n",
    ));
    let msg = &r3.diagnostics.iter().find(|d| d.code == "TY204").expect("TY204").message;
    assert!(msg.contains("lib.A") && msg.contains("r3.typy:2"), "{msg}");

    let local_vs_top = check_source(concat!(
        "class A:\n    def q(self) -> int:\n        return 3\n",
        "def k(a: A) -> int:\n    return a.q()\n",
        "def f() -> int:\n    class A:\n        pass\n    return k(A())\n",
    ), "lt.typy").diagnostics;
    let lmsg = &local_vs_top.iter().find(|d| d.code == "TY204").expect("TY204").message;
    assert!(lmsg.contains("lt.typy:1") && lmsg.contains("lt.typy:7"), "{lmsg}");

    proj.file("m1.typy", "class A:\n    public v: int = 1\n");
    proj.file("m2.typy", "class A:\n    public v: int = 2\n");
    let m12 = proj.check_src("m12.typy", "import m1\nimport m2\ndef f(a: m1.A) -> int:\n    return a.v\nprint(f(m2.A()))\n");
    let mmsg = &m12.diagnostics.iter().find(|d| d.code == "TY204").expect("TY204").message;
    assert!(mmsg.contains("m1.A") && mmsg.contains("m2.A"), "{mmsg}");

    let plain = check_source("const x: int = \"s\"\n", "pl.typy").diagnostics;
    assert!(plain[0].message.contains("'str'") && plain[0].message.contains("'int'") && !plain[0].message.contains("pl.typy"), "{plain:?}");
}

#[test]
fn issue_272_nullable_attribute_hint_and_cli_output()
{
    let src_bin = concat!(
        "class N:\n    public v: int | None = 1\n",
        "def f(n: N) -> int:\n",
        "    if n.v is not None:\n        return n.v + 1\n",
        "    return 0\n",
    );
    let d1 = check_source(src_bin, "r4.typy").diagnostics;
    assert_eq!(d1.len(), 1);
    assert_eq!(d1[0].code, "TY206");
    assert!(d1[0].hint.as_deref().is_some_and(|h| h.contains("const v = n.v")), "{d1:?}");

    let src_ret = concat!(
        "class N:\n    public v: int | None = 1\n",
        "def f(n: N) -> int:\n",
        "    if n.v is not None:\n        return n.v\n",
        "    return 0\n",
    );
    let d2 = check_source(src_ret, "r4b.typy").diagnostics;
    assert_eq!(d2.len(), 1);
    assert_eq!(d2[0].code, "TY204");
    assert!(d2[0].hint.as_deref().is_some_and(|h| h.contains("const v = n.v")), "{d2:?}");

    let tmp = TempDir::new("diag272");
    let r4 = tmp.write("r4.typy", src_bin);
    let out = Command::new(TYTHON).args(["check", r4.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("TY206") && err.contains("help:") && err.contains("const v = n.v"), "{err}");
}
