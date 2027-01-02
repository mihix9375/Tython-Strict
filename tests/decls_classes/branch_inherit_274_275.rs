//! Regression tests for #274, #275 (branch-union class inheritance), and #277 (local class inheritance).

use std::process::Command;

use crate::common::{assert_ok_run, codes, find_python, has_err, TestProject};
use tython::codegen::emit_python;

fn run_ws(tag: &str, files: &[(&str, &str)], entry: &str, expected: &[&str])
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
fn issue_274_branch_class_inheritance_four_cases()
{
    let exc_src = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class E(Exception):\n        pass\n",
        "else:\n    class E(Exception):\n        pass\n",
        "class F(E):\n    pass\n",
        "try:\n    raise F(\"x\")\n",
        "except E as e:\n    print(\"caught\", e)\n",
    );
    assert_ok_run("i274_exc", exc_src, &["caught x"]);

    let elif_src = concat!(
        "import sys\n",
        "if len(sys.argv) > 9:\n    class K:\n        public v: int = 1\n",
        "elif len(sys.argv) > 5:\n    class K:\n        public v: int = 2\n",
        "else:\n    class K:\n        public v: int = 3\n",
        "class L(K):\n    pass\n",
        "def f(k: K) -> int:\n    return k.v\n",
        "print(f(L()))\n",
    );
    assert_ok_run("i274_elif", elif_src, &["3"]);

    let dc_src = concat!(
        "import sys\nfrom dataclasses import dataclass\n",
        "if len(sys.argv) > 5:\n    @dataclass\n    class K:\n        v: int = 1\n",
        "else:\n    @dataclass\n    class K:\n        v: int = 2\n",
        "@dataclass\nclass L(K):\n    w: int = 5\n",
        "print(L(3, 4))\nprint(L(v=3, w=4))\n",
    );
    assert_ok_run("i274_dc", dc_src, &["L(v=3, w=4)"]);

    let br_mod = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        public v: int = 1\n",
        "else:\n    class K:\n        public v: int = 2\n",
    );
    let main_mod = "from br import K\nclass L(K):\n    pass\nprint(L().v)\n";
    run_ws("i274_from", &[("br.typy", br_mod), ("main.typy", main_mod)], "main.typy", &["2"]);
}

#[test]
fn issue_275_branch_subclass_requires_intersection_for_writes_and_calls()
{
    let attr_and_method = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n",
        "    class K:\n        public v: int = 1\n        def m(self, a: int) -> int:\n            return a\n",
        "else:\n",
        "    class K:\n        public v: str = \"a\"\n        def m(self, a: str) -> int:\n            return len(a) + len(self.v)\n",
        "class L(K):\n    pass\n",
        "const l = L()\n",
        "l.v = 5\n",
        "print(l.m(3))\n",
    );
    let cs = codes(attr_and_method);
    assert!(cs.iter().filter(|c| *c == "TY204").count() >= 2, "{cs:?}");

    let init_src = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        def __init__(self, x: int) -> None:\n            pass\n",
        "else:\n    class K:\n        def __init__(self, x: str) -> None:\n            pass\n",
        "class L(K):\n    pass\nconst x = L(3)\n",
    );
    assert!(has_err(init_src, "TY204"), "{:?}", codes(init_src));

    let super_src = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        def __init__(self, x: int) -> None:\n            pass\n",
        "else:\n    class K:\n        def __init__(self, x: str) -> None:\n            pass\n",
        "class L(K):\n    def __init__(self) -> None:\n        super().__init__(3)\n",
    );
    assert!(has_err(super_src, "TY204"), "{:?}", codes(super_src));

    let kw_name = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        def m(self, a: int) -> int:\n            return a\n",
        "else:\n    class K:\n        def m(self, b: int) -> int:\n            return b\n",
        "class L(K):\n    pass\nconst x = L().m(a=3)\n",
    );
    assert!(has_err(kw_name, "TY204"), "{:?}", codes(kw_name));

    let opt_default = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        def m(self, a: int = 1) -> int:\n            return a\n",
        "else:\n    class K:\n        def m(self, a: int) -> int:\n            return a\n",
        "class L(K):\n    pass\nconst x = L().m()\n",
    );
    assert!(has_err(opt_default, "TY204"), "{:?}", codes(opt_default));

    let abs_one = concat!(
        "import sys\nfrom abc import ABC, abstractmethod\n",
        "if len(sys.argv) > 5:\n    class K(ABC):\n        @abstractmethod\n        def m(self) -> int: ...\n",
        "else:\n    class K(ABC):\n        def m(self) -> int:\n            return 1\n",
        "class L(K):\n    pass\nconst x = L()\n",
    );
    assert!(has_err(abs_one, "TY204"), "{:?}", codes(abs_one));

    let eq_unhash = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        def __eq__(self, other: object) -> bool:\n            return True\n",
        "else:\n    class K:\n        pass\n",
        "class L(K):\n    pass\nconst s = {L()}\n",
    );
    assert!(has_err(eq_unhash, "TY204"), "{:?}", codes(eq_unhash));

    let priv_both = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        private v: int = 1\n",
        "else:\n    class K:\n        private v: int = 2\n",
        "class L(K):\n    pass\nprint(L().v)\n",
    );
    assert!(has_err(priv_both, "TY211"), "{:?}", codes(priv_both));
}

#[test]
fn issue_277_and_264_local_class_inheritance_and_effects()
{
    let local_inh = concat!(
        "def f() -> int:\n",
        "    class K:\n        public v: int = 1\n",
        "    class L(K):\n        pass\n",
        "    return L().v\n",
        "print(f())\n",
    );
    assert_ok_run("i277_basic", local_inh, &["1"]);

    let local_eff = concat!(
        "def f() -> int:\n",
        "    let g: int | None = 1\n",
        "    class K:\n        def bump(self) -> None:\n            g = None\n",
        "    class L(K):\n        pass\n",
        "    if g is not None:\n        L().bump()\n        return g + 1\n",
        "    return 0\n",
    );
    assert!(has_err(local_eff, "TY206"), "{:?}", codes(local_eff));
}
