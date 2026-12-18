//! Regression tests covering Issues #11 through #21.

mod common;

use std::process::Command;
use common::{assert_ok_run, assert_ok_run_no_ruff, codes, find_python, TempDir};
use tython::analysis::checker::check_source;
use tython::codegen::emit_python;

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
    let py = emit_python(&res, true);
    let tmp = TempDir::new("iss11_err");
    tmp.write("b_cls.py", &py);
    let (prog, pfx) = find_python();
    let check_bad = concat!(
        "import b_cls\n",
        "for fn, arg in [(b_cls.g, 42), (b_cls.ps, [1, 2]), (b_cls.cls, 'str')]:\n",
        "    try:\n        fn(arg)\n        raise AssertionError(f'did not reject {fn.__name__}')\n",
        "    except TypeError:\n        pass\nprint('ALL_REJECTED')\n",
    );
    let out = Command::new(prog).args(pfx).args(["-c", check_bad]).current_dir(&tmp.0).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ALL_REJECTED"), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn test_issue_12_13_14_15_privacy_and_inheritance_soundness()
{
    let pat_priv = "class Circle:\n    private r: int\n    def __init__(self, r: int) -> None:\n        self.r = r\ndef f(s: Circle) -> int:\n    match s:\n        case Circle(r=r):\n            return r\n    return 0\n";
    assert_eq!(codes(pat_priv), vec!["TY211"]);

    let bad_meth = "class A:\n    def f(self, x: int) -> int:\n        return x\nclass B(A):\n    def f(self, x: str) -> str:\n        return x\n";
    assert_eq!(codes(bad_meth), vec!["TY204"]);

    let bad_field = "class A:\n    public x: int\n    def __init__(self) -> None:\n        self.x = 1\nclass B(A):\n    public x: str\n    def __init__(self) -> None:\n        self.x = \"a\"\n";
    assert_eq!(codes(bad_field), vec!["TY204"]);

    let priv_narrow = "class A:\n    public def f(self) -> int:\n        return 1\nclass B(A):\n    private def f(self) -> int:\n        return 2\n";
    assert_eq!(codes(priv_narrow), vec!["TY211"]);
}

#[test]
fn test_issue_16_17_18_bom_super_and_property()
{
    assert_ok_run("iss16", "\u{feff}const X: int = 1\nprint(X)\n", &["1"]);

    let sup = concat!(
        "class A:\n    public x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n    def tag(self) -> str:\n        return \"A\"\n",
        "class B(A):\n    public y: int\n    def __init__(self, x: int, y: int) -> None:\n        super().__init__(x)\n        self.y = y\n    def tag(self) -> str:\n        return super().tag() + \"B\"\n",
        "const b: B = B(3, 4)\nprint(b.x, b.y, b.tag())\n",
    );
    assert_ok_run("iss17", sup, &["3 4 AB"]);

    let prop_ok = concat!(
        "class P:\n    private v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n",
        "    @property\n    def val(self) -> int:\n        return self.v\n",
        "    @val.setter\n    def val(self, nv: int) -> None:\n        self.v = nv\n",
        "const p = P(1)\np.val = 5\nconst n: int = p.val\nprint(n + 1)\n",
    );
    assert_ok_run("iss18", prop_ok, &["6"]);
    assert_eq!(codes("class P:\n    @property\n    def val(self) -> int:\n        return 1\nP().val()\n"), vec!["TY204"]);
    assert_eq!(codes("class P:\n    @property\n    def val(self) -> int:\n        return 1\nP().val = 2\n"), vec!["TY204"]);
}

#[test]
fn test_issue_19_20_assign_narrowing_and_abs_round()
{
    let n19 = concat!(
        "def f1(x: int | None) -> int:\n    if x is None:\n        x = 0\n    return x\n",
        "def f2() -> int:\n    let x: int | None = None\n    x = 5\n    return x\n",
        "def f3(x: int | None) -> int:\n    while x is None:\n        x = 7\n    return x\n",
        "print(f1(None), f2(), f3(None))\n",
    );
    assert_ok_run("iss19", n19, &["0 5 7"]);

    let n20 = "let a: int = abs(-3)\nlet e: int = round(2.5)\nlet g: float = round(2.5, 1)\nprint(a, e, g)\n";
    assert_ok_run("iss20", n20, &["3 2 2.5"]);
}

#[test]
fn test_issue_21_deep_expressions_and_live_cli()
{
    let parens = format!("const X: int = {0}1{1}\nprint(X)\n", "(".repeat(200), ")".repeat(200));
    assert!(check_source(&parens, "p200.typy").diagnostics.is_empty());

    let brackets = format!("const X = {0}1{1}\nprint(X)\n", "[".repeat(200), "]".repeat(200));
    assert!(check_source(&brackets, "b200.typy").diagnostics.is_empty());

    let mut terms = Vec::with_capacity(2000);
    for _ in 0..2000 { terms.push("1"); }
    let sum2000 = format!("const X: int = {}\nprint(X)\n", terms.join("+"));
    let res_sum = assert_ok_run_no_ruff("iss21_sum", &sum2000, &["2000"]);
    assert!(res_sum.diagnostics.is_empty());

    let un_neg = format!("const X: int = {}1\n", "-".repeat(1000));
    assert!(check_source(&un_neg, "neg1000.typy").diagnostics.is_empty());

    let un_not = format!("const B: bool = {}True\n", "not ".repeat(1000));
    assert!(check_source(&un_not, "not1000.typy").diagnostics.is_empty());

    let too_deep = format!("const X: int = {0}1{1}\n", "(".repeat(300), ")".repeat(300));
    assert_eq!(codes(&too_deep), vec!["TY001"]);

    let tmp = TempDir::new("iss21_bin");
    let p_sum = tmp.write("sum2000.typy", &sum2000);
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["check", p_sum.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}
