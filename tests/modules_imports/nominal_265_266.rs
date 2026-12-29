//! Regression tests for #265 (nominal class identity) and #266 (cross-module TypeRef/GenericRef).

use std::process::Command;

use crate::common::{find_python, TestProject};
use tython::analysis::checker::{check_source, CheckResult};
use tython::codegen::{emit_pyi, emit_python};

const LIB_TYPY: &str = concat!(
    "class A:\n",
    "    def m(self) -> int:\n        return 1\n",
    "    def other(self) -> B:\n        return B(self)\n",
    "class B:\n",
    "    public a: A\n",
    "    def __init__(self, a: A) -> None:\n        self.a = a\n",
    "    def get(self) -> A:\n        return self.a\n",
    "class T[X]:\n",
    "    public x: X\n",
    "    def __init__(self, x: X) -> None:\n        self.x = x\n",
    "    def first(self) -> T[X]:\n        return self\n",
    "    def map[U](self, f: Callable[[X], U]) -> T[U]:\n        return T(f(self.x))\n",
    "    def pair_list(self) -> list[T[X]]:\n        return [self]\n",
);

fn check_ws(tag: &str, files: &[(&str, &str)], entry: &str) -> (TestProject, CheckResult)
{
    let proj = TestProject::new(tag);
    for (rel, body) in files { proj.file(rel, body); }
    let res = proj.check(entry);
    (proj, res)
}

fn ws_codes(tag: &str, files: &[(&str, &str)], entry: &str) -> Vec<String>
{
    check_ws(tag, files, entry).1.diagnostics.into_iter().map(|d| d.code).collect()
}

fn assert_ws_ok_run(tag: &str, files: &[(&str, &str)], entry: &str, expected: &[&str])
{
    let proj = TestProject::new(tag);
    for (rel, body) in files { proj.file(rel, body); }
    for (rel, _) in files
    {
        if !rel.ends_with(".typy") { continue; }
        let res = proj.check(rel);
        assert!(res.diagnostics.is_empty(), "{tag}/{rel} errors: {:?}", res.diagnostics);
        proj.file(&rel.replace(".typy", ".py"), &emit_python(&res, true));
    }
    let entry_py = proj.root().join(entry.replace(".typy", ".py"));
    let (prog, pfx) = find_python();
    let out = Command::new(prog).args(pfx).arg(&entry_py).current_dir(proj.root()).output().expect("run py");
    assert!(out.status.success(), "{tag} runtime err:\n{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    for exp in expected { assert!(stdout.contains(exp), "{tag} missing '{exp}' in {stdout:?}"); }
}

#[test]
fn issue_265_nominal_identity_and_same_name_subclass()
{
    let local_vs_top = concat!(
        "class A:\n    def q(self) -> int:\n        return 3\n",
        "def k(a: A) -> int:\n    return a.q()\n",
        "def f() -> int:\n    class A:\n        pass\n    return k(A())\n",
    );
    assert!(check_source(local_vs_top, "lvt.typy").diagnostics.iter().any(|d| d.code == "TY204"));

    let main_vs_mod = concat!(
        "import lib\n",
        "class A:\n    pass\n",
        "def k(a: lib.A) -> int:\n    return a.m()\n",
        "print(k(A()))\n",
    );
    let cs = ws_codes("i265_2", &[("lib.typy", LIB_TYPY), ("main.typy", main_vs_mod)], "main.typy");
    assert!(cs.contains(&"TY204".to_string()), "{cs:?}");

    let same_name_sub = "import lib\nclass B(lib.B):\n    pass\nprint(B(lib.A()).get().m())\n";
    assert_ws_ok_run("i265_3", &[("lib.typy", LIB_TYPY), ("main.typy", same_name_sub)], "main.typy", &["1"]);

    let m1_vs_m2 = "import m1\nimport m2\ndef k(a: m1.A) -> int:\n    return a.m()\nprint(k(m2.A()))\n";
    let m12 = "class A:\n    def m(self) -> int:\n        return 1\n";
    let cs12 = ws_codes("i265_m12", &[("m1.typy", m12), ("m2.typy", m12), ("main.typy", m1_vs_m2)], "main.typy");
    assert!(cs12.contains(&"TY204".to_string()), "{cs12:?}");
}

#[test]
fn issue_265_peripherals_local_sub_privacy_order_dc_match_boundary()
{
    let local_inherit_outer = concat!(
        "class A:\n    def q(self) -> int:\n        return 3\n",
        "def f() -> int:\n",
        "    class A(A):\n        pass\n",
        "    return 0\n",
    );
    assert!(!check_source(local_inherit_outer, "linh.typy").diagnostics.is_empty());
    let local_sub_lib = "import lib\ndef f() -> int:\n    class B(lib.B):\n        pass\n    return B(lib.A()).get().m()\nprint(f())\n";
    assert_ws_ok_run("i265_linh", &[("lib.typy", LIB_TYPY), ("main.typy", local_sub_lib)], "main.typy", &["1"]);

    let lib_priv = "class A:\n    private x: int\n    def __init__(self) -> None:\n        self.x = 1\n";
    let priv_main = "import lib\nclass A:\n    def peek(self, o: lib.A) -> int:\n        return o.x\n";
    let pcs = ws_codes("i265_priv", &[("lib.typy", lib_priv), ("main.typy", priv_main)], "main.typy");
    assert!(pcs.contains(&"TY211".to_string()), "{pcs:?}");

    let lib_ord = "from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int\n";
    let ord_main = "from dataclasses import dataclass\nimport lib\n@dataclass(order=True)\nclass A:\n    x: int\nconst b = A(1) < lib.A(2)\n";
    let ocs = ws_codes("i265_ord", &[("lib.typy", lib_ord), ("main.typy", ord_main)], "main.typy");
    assert!(ocs.contains(&"TY204".to_string()), "{ocs:?}");

    let lib_dc = "from dataclasses import dataclass\n@dataclass\nclass B:\n    x: int\n";
    let dc_main = "from dataclasses import dataclass\nimport lib\n@dataclass\nclass B(lib.B):\n    y: int\nprint(B(1, 2).x + B(1, 2).y)\n";
    assert_ws_ok_run("i265_dc", &[("lib.typy", lib_dc), ("main.typy", dc_main)], "main.typy", &["3"]);

    let union_match = concat!(
        "import lib\n",
        "class A:\n    def q(self) -> int:\n        return 2\n",
        "def h(v: A | lib.A) -> int:\n",
        "    if isinstance(v, lib.A):\n        return v.m()\n",
        "    return v.q()\n",
        "print(h(A()), h(lib.A()))\n",
    );
    assert_ws_ok_run("i265_uni", &[("lib.typy", LIB_TYPY), ("main.typy", union_match)], "main.typy", &["2 1"]);

    let bnd_main = concat!(
        "import lib\n",
        "class A:\n    def q(self) -> int:\n        return 2\n",
        "@boundary\n",
        "def h(x: lib.A, y: A) -> int:\n    return x.m() + y.q()\n",
        "print(h(lib.A(), A()))\n",
    );
    assert_ws_ok_run("i265_bnd", &[("lib.typy", LIB_TYPY), ("main.typy", bnd_main)], "main.typy", &["3"]);
}

#[test]
fn issue_266_cross_module_generics_cycles_and_partial_imports()
{
    let c1 = "import lib\nprint(lib.T(1).first().x + 1)\n";
    assert_ws_ok_run("i266_1", &[("lib.typy", LIB_TYPY), ("main.typy", c1)], "main.typy", &["2"]);

    let c2 = "import lib\nprint(lib.A().other().get().other().a.m())\n";
    assert_ws_ok_run("i266_2", &[("lib.typy", LIB_TYPY), ("main.typy", c2)], "main.typy", &["1"]);

    let c3 = "from lib import A\nprint(A().other().get().m())\n";
    assert_ws_ok_run("i266_3", &[("lib.typy", LIB_TYPY), ("main.typy", c3)], "main.typy", &["1"]);

    let list_app = "import lib\nconst xs = lib.T(1).pair_list()\nxs.append(lib.T(2))\nprint(xs[1].x)\n";
    assert_ws_ok_run("i266_app", &[("lib.typy", LIB_TYPY), ("main.typy", list_app)], "main.typy", &["2"]);

    let map_gen = "import lib\nprint(lib.T(1).map(str).x)\n";
    assert_ws_ok_run("i266_map", &[("lib.typy", LIB_TYPY), ("main.typy", map_gen)], "main.typy", &["1"]);

    let mod_a = "class Leaf:\n    def v(self) -> int:\n        return 9\n";
    let mod_b = "from mod_a import Leaf\nclass Mid:\n    def leaf(self) -> Leaf:\n        return Leaf()\n";
    let mod_c = "import mod_b\nprint(mod_b.Mid().leaf().v())\n";
    assert_ws_ok_run("i266_chain", &[("mod_a.typy", mod_a), ("mod_b.typy", mod_b), ("main.typy", mod_c)], "main.typy", &["9"]);

    let unimp = "from lib import A\nconst b: B = A().other()\n";
    let ucs = ws_codes("i266_unimp", &[("lib.typy", LIB_TYPY), ("main.typy", unimp)], "main.typy");
    assert!(ucs.contains(&"TY102".to_string()), "{ucs:?}");

    let (_proj, res) = check_ws("i266_pyi", &[("lib.typy", LIB_TYPY), ("main.typy", "import lib\nconst x = lib.T(1).first()\n")], "main.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let (py, pyi) = (emit_python(&res, false), emit_pyi(&res));
    assert!(!py.contains("::") && !pyi.contains("::") && !py.contains(".typy#") && !pyi.contains(".typy#"), "py={py}\npyi={pyi}");
}
