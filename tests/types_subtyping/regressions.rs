//! Type, alias, variance, generic, and object-semantics regressions (#3, #4–#5, #10, #31, #38, #71, #83, #92, #130, #136, #149, #164, #170, #173, #203, #239, audit c1–c3).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes, err_msgs, find_python, TempDir};
use std::process::Command;
use tython::codegen::{emit_pyi, emit_python};

#[test]
fn test_issue_03_param_kind_pos_only_and_kw_only()
{
    let kw_ok = "def run(a: int, *, flag: bool = False) -> int:\n    return a if not flag else a + 1\nprint(run(1, flag=True))\n";
    let res_kw = assert_ok_run("iss03_kw", kw_ok, &["2"]);
    assert!(emit_python(&res_kw, true).contains("def run(a: int, *, flag: bool = False)"));
    assert!(emit_pyi(&res_kw).contains("def run(a: int, *, flag: bool = ...)"));
    assert_eq!(codes("def run(a: int, *, flag: bool = False) -> int:\n    return a\nrun(1, True)\n"), vec!["TY204"]);

    let pos_ok = "def f(a: int, /, b: int) -> int:\n    return a + b\nprint(f(1, 2))\n";
    let res_pos = assert_ok_run("iss03_pos", pos_ok, &["3"]);
    assert!(emit_python(&res_pos, true).contains("def f(a: int, /, b: int)"));
    assert!(emit_pyi(&res_pos).contains("def f(a: int, /, b: int)"));
    assert_eq!(codes("def f(a: int, /, b: int) -> int:\n    return a + b\nf(a=1, b=2)\n"), vec!["TY204"]);
}

#[test]
fn test_issue_04_05_71_recursive_and_forward_aliases()
{
    let rec = concat!(
        "type Node = {\"v\": int, \"next\"?: Node}\n",
        "type Tree = {\"v\": int, \"kids\": list[Tree]}\n",
        "def f(n: Node) -> int:\n    return n[\"v\"]\n",
        "@boundary\ndef walk(t: Tree) -> int:\n    return t[\"v\"] + len(t[\"kids\"])\n",
        "print(f({\"v\": 1, \"next\": {\"v\": 2}}), walk({\"v\": 10, \"kids\": [{\"v\": 20, \"kids\": []}]}))\n",
    );
    let res = assert_ok_run("iss04", rec, &["1 11"]);
    let tmp = TempDir::new("iss04_b");
    tmp.write("rec_m.py", &emit_python(&res, true));
    let (prog, pfx) = find_python();
    let bad = Command::new(prog).args(pfx).args(["-c", "import rec_m\ntry:\n    rec_m.walk({'v': 1, 'kids': [{'v': 'bad', 'kids': []}]})\n    raise AssertionError()\nexcept TypeError:\n    print('CAUGHT')"]).current_dir(&tmp.0).output().unwrap();
    assert!(bad.status.success() && String::from_utf8_lossy(&bad.stdout).contains("CAUGHT"), "stderr: {}", String::from_utf8_lossy(&bad.stderr));

    let fwd = concat!(
        "type Outer = {\"inner\": Inner}\ntype Inner = {\"x\": int}\n",
        "def g(x: Later) -> int:\n    return x[\"a\"]\ntype Later = {\"a\": int}\n",
        "const o: Outer = {\"inner\": {\"x\": 7}}\nprint(o[\"inner\"][\"x\"], g({\"a\": 9}))\n",
    );
    assert_ok_run("iss05", fwd, &["7 9"]);
    assert!(codes("type U = dict[str, int] | U\nlet x: U = {\"a\": 1}\n").contains(&"TY102".to_string()));
}

#[test]
fn test_issue_10_interface_param_names()
{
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

#[test]
fn test_issue_31_38_83_92_invariance_hashable_and_callable()
{
    assert_eq!(codes("type A = {\"x\": int}\ntype B = {\"x\": int | str}\nconst a: A = {\"x\": 1}\nconst b: B = a\n"), vec!["TY204"]);
    assert_eq!(codes("interface H:\n    v: int | None\nclass A:\n    public v: int\n    def __init__(self) -> None:\n        self.v = 1\ndef clear(h: H) -> None:\n    h.v = None\nclear(A())\n"), vec!["TY204"]);
    assert_eq!(codes("type A = {\"id\": int}\ntype B = {\"id\": int, \"name\"?: str}\ntype C = {\"id\": int, \"name\": int}\nconst c: C = {\"id\": 1, \"name\": 5}\nconst a: A = c\nconst b: B = a\n"), vec!["TY204"]);
    assert!(codes("const d: dict[list[int], int] = {[1]: 1}\n").contains(&"TY204".to_string()));
    assert!(codes("const s: set[list[int]] = {[1]}\n").contains(&"TY204".to_string()));
    assert_eq!(codes("let d: dict[dict[str, int], int]\n"), vec!["TY204"]);
    assert!(codes("def cp[T](a: list[T], b: list[T]) -> None:\n    pass\nconst li: list[int] = [1]\nconst lf: list[float] = [1.0]\ncp(li, lf)\n").contains(&"TY204".to_string()));
    assert_ok_run("iss92", "from collections.abc import Callable\ndef f(x: int) -> int:\n    return x + 1\nconst g: Callable[..., int] = f\nprint(g(5))\n", &["6"]);
}

#[test]
fn test_issue_130_136_149_164_170_173_203_239_generics_and_protocols()
{
    let s130 = concat!(
        "def first[T](xs: list[T], default: T) -> T:\n    return xs[0] if xs else default\n",
        "def merge[K, V](a: dict[K, V], b: dict[K, V]) -> dict[K, V]:\n    return {**a, **b}\n",
        "print(first([1], 2.5))\nprint(merge({\"a\": 1}, {\"b\": 2.5}))\n",
    );
    assert_ok_run("iss130", s130, &["1", "{'a': 1, 'b': 2.5}"]);
    assert!(codes("def cp[T](a: list[T], b: list[T]) -> list[T]:\n    return a\nconst li: list[int] = [1]\nconst lf: list[float] = [1.5]\ncp(li, lf)\n").contains(&"TY204".to_string()));

    let b136 = concat!(
        "from collections.abc import Callable\nclass Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "    def map[U](self, f: Callable[[T], U]) -> Box[U]:\n        return Box(f(self.v))\n",
        "const b: Box[int] = Box(3)\nconst c: Box[int] = b.map(str)\nprint(c.v + 1)\n",
    );
    assert!(codes(b136).contains(&"TY204".to_string()));
    assert_ok_run("iss136_ok", &b136.replace("c: Box[int]", "c: Box[str]").replace("c.v + 1", "c.v + \"!\""), &["3!"]);
    assert_ok_run("iss149", "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n    def other(self, o: Box[T]) -> Box[T]:\n        return o\nprint(Box(1).other(Box(2)).v)\n", &["2"]);
    assert_ok_run("iss212", "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n    @classmethod\n    def make(cls, x: T) -> Box[T]:\n        return cls(x)\nprint(Box.make(2).v)\n", &["2"]);
    assert_ok_run("iss164", "from collections.abc import Sequence, Mapping\ndef f(xs: Sequence[int], m: Mapping[str, int]) -> int:\n    return len(xs) + len(m)\nprint(f([1], {\"a\": 1}))\n", &["2"]);
    assert_ok_run("iss170", "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\nconst b = Box[int](3)\nprint(b.v + 1)\n", &["4"]);
    assert_ok_run("iss173_none", "from typing import Literal\nconst a: Literal[None, 1] = None\nprint(a)\n", &["None"]);
    assert_ok_run_no_ruff("iss173_bytes", "from typing import Literal\nconst a: Literal[b\"x\"] = b\"x\"\nprint(a)\n", &["b'x'"]);
    assert!(codes("from typing import Literal\nconst a: Literal[b\"x\"] = b\"y\"\n").contains(&"TY204".to_string()));
    let s203 = concat!(
        "from collections.abc import Sequence\ndef first[T](xs: Sequence[T]) -> T:\n    return xs[0]\n",
        "def g(s: Sequence[int]) -> int:\n    match s:\n        case [a, b]:\n            return a + b\n        case _:\n            return 0\n",
        "const t: tuple[int, int] = (1, 2)\nprint(first(t) + 1, first(\"ab\").upper(), first(range(2)) + 1, g([1, 2]), g((3, 4)))\n",
    );
    assert_ok_run_no_ruff("iss203", s203, &["2 A 1 3 7"]);
    assert!(err_codes("class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n    @staticmethod\n    def sm(x: T) -> T:\n        return x\nprint(Box.sm(3))\n").is_empty());
}

#[test]
fn audit_c1_c2_c3_object_semantics_and_diagnostics()
{
    let c1_obj = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef f(x: object, y: object) -> list[object]:\n    if x is not None and y is not None:\n        return srt([x, y])\n    return []\n";
    assert!(err_msgs(c1_obj).iter().any(|(c, m)| c == "TY204" && m.contains("'object'")));
    let c1_unk = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nconst ys: list[unknown] = [1, \"a\"]\nprint(srt(ys))\n";
    assert!(err_msgs(c1_unk).iter().any(|(c, m)| c == "TY204" && m.contains("'unknown'")));
    assert!(err_codes("def f(flag: bool) -> object:\n    if flag:\n        return\n    return 1\n").is_empty());
    let c3 = "def f(x: object) -> None:\n    if isinstance(x, int):\n        print(x + 1)\n    print(sorted([x]))\n";
    assert!(err_msgs(c3).iter().any(|(c, m)| c == "TY204" && m.contains("'object'") && !m.contains("unknown")));
}
