//! Regression tests covering Issues #33 through #45.

mod common;

use common::{assert_ok_run, codes};

#[test]
fn test_issue_33_34_property_init_and_isinstance_rejects()
{
    assert_eq!(codes("class A:\n    public n: int\n"), vec!["TY204"]);
    assert_eq!(codes("interface G:\n    v: int\nclass A(G):\n    pass\n"), vec!["TY204"]);

    assert_eq!(codes("type P = {\"x\": int}\ndef f(x: unknown) -> int:\n    if isinstance(x, P):\n        return 1\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("interface G:\n    def g(self) -> int:\n        ...\ndef f(x: unknown) -> int:\n    if isinstance(x, G):\n        return 1\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("type U = int\ndef f(x: unknown) -> int:\n    if isinstance(x, U):\n        return 1\n    return 0\n"), vec!["TY204"]);
}

#[test]
fn test_issue_35_36_37_async_raise_and_decorators()
{
    assert_eq!(codes("async def g() -> int:\n    return 1\nconst n: int = g()\n"), vec!["TY204"]);
    let async_ok = concat!(
        "import asyncio\n",
        "async def g() -> int:\n    return 21\n",
        "async def f() -> int:\n    return (await g()) * 2\n",
        "print(asyncio.run(f()))\n",
    );
    assert_ok_run("iss35", async_ok, &["42"]);

    assert_eq!(codes("def f() -> int:\n    raise \"x\"\n"), vec!["TY204"]);
    assert_eq!(codes("def f() -> int:\n    raise 5\n"), vec!["TY204"]);

    let bad_dec = "def d(f: unknown) -> int:\n    return 1\n@d\ndef g() -> str:\n    return \"a\"\ng()\n";
    assert_eq!(codes(bad_dec), vec!["TY204"]);
    let ok_dec = "def d(f: unknown) -> int:\n    return 99\n@d\ndef g() -> str:\n    return \"a\"\nconst n: int = g\nprint(n)\n";
    assert_ok_run("iss37", ok_dec, &["99"]);
}

#[test]
fn test_issue_38_39_40_hashable_class_calls_and_self()
{
    assert!(codes("const d: dict[list[int], int] = {[1]: 1}\n").contains(&"TY204".to_string()));
    assert!(codes("const s: set[list[int]] = {[1]}\n").contains(&"TY204".to_string()));
    assert_eq!(codes("let d: dict[dict[str, int], int]\n"), vec!["TY204"]);

    let cls_call = "class A:\n    def f(self, x: int) -> int:\n        return x\n";
    assert_eq!(codes(&format!("{cls_call}print(A.f(1))\n")), vec!["TY204", "TY204"]);
    assert_ok_run("iss39", &format!("{cls_call}print(A.f(A(), 7))\n"), &["7"]);

    assert!(!codes("class A:\n    def f() -> int:\n        return 1\n").is_empty());
}

#[test]
fn test_issue_41_42_43_decl_order_unbound_local_and_self_cls_ann()
{
    assert_eq!(codes("print(g())\ndef g() -> int:\n    return 1\n"), vec!["TY202"]);
    assert!(codes("def f() -> int:\n    return LIMIT\nprint(f())\nconst LIMIT: int = 3\n").contains(&"TY202".to_string()));
    assert_eq!(codes("const x: int = 1\ndef f() -> int:\n    print(x)\n    const x: int = 2\n    return x\n"), vec!["TY202"]);

    let self_ref = concat!(
        "class Node:\n    public v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n",
        "    def add(self, o: Node) -> Node:\n        return Node(self.v + o.v)\n",
        "print(Node(1).add(Node(2)).v)\n",
    );
    assert_ok_run("iss43", self_ref, &["3"]);
}

#[test]
fn test_issue_44_45_escapes_and_default_param_order()
{
    let esc = "print(len(\"\\a\"), len(\"\\b\"), len(\"\\f\"), len(\"\\v\"), len(\"\\101\"), len(\"\\N{BULLET}\"))\n";
    assert_ok_run("iss44", esc, &["1 1 1 1 1 1"]);

    assert_eq!(codes("def f(a: int = 1, b: int) -> int:\n    return b\n"), vec!["TY001"]);
}
