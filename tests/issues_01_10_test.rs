//! Regression tests covering Issues #1 through #10.

mod common;

use std::process::Command;
use common::{assert_ok_run, codes, find_python, ruff_check, TempDir};
use tython::analysis::checker::check_source;
use tython::analysis::pyi_loader::load_pyi_symbols;
use tython::codegen::{emit_pyi, emit_python};

#[test]
fn test_issue_01_02_global_let_and_fstring_conversion()
{
    let s1 = concat!(
        "const MAX: int = 10\nlet count: int = 0\nlet total: int = 5\n",
        "def inc() -> int:\n    count += 1\n    total = total + count\n    return total\n",
        "def outer() -> int:\n    let n: int = 1\n    def inner() -> int:\n        n += 2\n        return n\n    return inner()\n",
        "print(inc(), outer(), MAX)\n",
    );
    assert_ok_run("iss01", s1, &["6 3 10"]);

    let s2 = "const S: str = \"x\"\nprint(f\"{S!r}|{S!s}|{S!a}|{S!r:>4}\")\n";
    assert_ok_run("iss02", s2, &["'x'|x|'x'| 'x'"]);
}

#[test]
fn test_issue_03_param_kind_pos_only_and_kw_only()
{
    let kw_ok = "def run(a: int, *, flag: bool = False) -> int:\n    return a if not flag else a + 1\nprint(run(1, flag=True))\n";
    assert_ok_run("iss03_kw", kw_ok, &["2"]);
    let res_kw = check_source(kw_ok, "kw.typy");
    assert!(emit_python(&res_kw, true).contains("def run(a: int, *, flag: bool = False)"));
    assert!(emit_pyi(&res_kw).contains("def run(a: int, *, flag: bool = ...)"));
    assert_eq!(codes("def run(a: int, *, flag: bool = False) -> int:\n    return a\nrun(1, True)\n"), vec!["TY204"]);

    let pos_ok = "def f(a: int, /, b: int) -> int:\n    return a + b\nprint(f(1, 2))\n";
    assert_ok_run("iss03_pos", pos_ok, &["3"]);
    let res_pos = check_source(pos_ok, "pos.typy");
    assert!(emit_python(&res_pos, true).contains("def f(a: int, /, b: int)"));
    assert!(emit_pyi(&res_pos).contains("def f(a: int, /, b: int)"));
    assert_eq!(codes("def f(a: int, /, b: int) -> int:\n    return a + b\nf(a=1, b=2)\n"), vec!["TY204"]);
}

#[test]
fn test_issue_04_05_recursive_and_forward_aliases()
{
    let rec = concat!(
        "type Node = {\"v\": int, \"next\"?: Node}\n",
        "type Tree = {\"v\": int, \"kids\": list[Tree]}\n",
        "def f(n: Node) -> int:\n    return n[\"v\"]\n",
        "@boundary\ndef walk(t: Tree) -> int:\n    return t[\"v\"] + len(t[\"kids\"])\n",
        "print(f({\"v\": 1, \"next\": {\"v\": 2}}), walk({\"v\": 10, \"kids\": [{\"v\": 20, \"kids\": []}]}))\n",
    );
    let res = assert_ok_run("iss04", rec, &["1 11"]);
    let py = emit_python(&res, true);
    let tmp = TempDir::new("iss04_b");
    tmp.write("rec_m.py", &py);
    let (prog, pfx) = find_python();
    let bad = Command::new(prog).args(pfx).args(["-c", "import rec_m\ntry:\n    rec_m.walk({'v': 1, 'kids': [{'v': 'bad', 'kids': []}]})\n    raise AssertionError()\nexcept TypeError:\n    print('CAUGHT')"]).current_dir(&tmp.0).output().unwrap();
    assert!(bad.status.success() && String::from_utf8_lossy(&bad.stdout).contains("CAUGHT"), "stderr: {}", String::from_utf8_lossy(&bad.stderr));

    let fwd = concat!(
        "type Outer = {\"inner\": Inner}\ntype Inner = {\"x\": int}\n",
        "def g(x: Later) -> int:\n    return x[\"a\"]\ntype Later = {\"a\": int}\n",
        "const o: Outer = {\"inner\": {\"x\": 7}}\nprint(o[\"inner\"][\"x\"], g({\"a\": 9}))\n",
    );
    assert_ok_run("iss05", fwd, &["7 9"]);
}

#[test]
fn test_issue_06_keyword_and_non_ident_dict_keys()
{
    let src = concat!(
        "type K = {\"class\": int, \"def-x\": str, \"from\": int}\n",
        "def f(k: K) -> int:\n    return k[\"class\"] + k[\"from\"]\n",
        "print(f({\"class\": 1, \"def-x\": \"a\", \"from\": 2}))\n",
    );
    let res = assert_ok_run("iss06", src, &["3"]);
    let pyi = emit_pyi(&res);
    let tmp = TempDir::new("iss06_pyi");
    let pyi_p = tmp.write("k.pyi", &pyi);
    ruff_check(&pyi_p);
    let (_, env, diags) = load_pyi_symbols(&pyi_p);
    assert!(diags.is_empty(), "{diags:?}");
    assert!(env.contains_key("K"));
}

#[test]
fn test_issue_07_08_bases_and_const_rebind()
{
    assert_eq!(codes("class A(B):\n    pass\nclass B:\n    pass\n"), vec!["TY202"]);
    assert!(!codes("class A(B):\n    pass\nclass B(A):\n    pass\n").is_empty());

    let c_exc = "const X: int = 1\ntry:\n    raise ValueError(\"a\")\nexcept ValueError as X:\n    pass\n";
    assert_eq!(codes(c_exc), vec!["TY203"]);
    assert_eq!(codes("const X: int = 1\nfor X in [1]:\n    pass\n"), vec!["TY203"]);
    assert_eq!(codes("const X: int = 1\nmatch 2:\n    case X:\n        pass\n"), vec!["TY203"]);
}

#[test]
fn test_issue_09_10_isinstance_bool_and_interface_param_names()
{
    assert_eq!(codes("def f(x: bool | str) -> int:\n    if isinstance(x, int):\n        return x\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("def g(r: int) -> bool:\n    return isinstance(r, bool)\n"), vec!["TY204"]);
    let unk = concat!(
        "def f(x: unknown) -> int:\n    if isinstance(x, int):\n        return x\n    return 0\n",
        "let r: int = f(True)\nlet n: int = f(5)\nprint(r, n)\n",
    );
    let res09 = assert_ok_run("iss09", unk, &["0 5"]);
    assert!(emit_python(&res09, true).contains("bool"));

    let bad_iface = concat!(
        "interface Named:\n    def greet(self, who: str) -> str:\n        ...\n",
        "class A:\n    def greet(self, other: str) -> str:\n        return other\n",
        "def f(n: Named) -> str:\n    return n.greet(who=\"x\")\nprint(f(A()))\n",
    );
    assert_eq!(codes(bad_iface), vec!["TY204"]);

    let pos_iface = concat!(
        "interface Pos:\n    def add(self, a: int, /, b: int) -> int:\n        ...\n",
        "class Impl:\n    def add(self, x: int, /, b: int) -> int:\n        return x + b\n",
        "const p: Pos = Impl()\nprint(p.add(2, 3))\n",
    );
    assert_ok_run("iss10_pos", pos_iface, &["5"]);
}
