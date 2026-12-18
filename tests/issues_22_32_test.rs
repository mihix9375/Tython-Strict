//! Regression tests covering Issues #22 through #32.

mod common;

use common::{assert_ok_run, codes};

#[test]
fn test_issue_22_for_and_try_do_not_leak_narrowing()
{
    let for_leak = "def f(x: int | None, xs: list[int]) -> int:\n    for i in xs:\n        if x is None:\n            continue\n    return x + 1\n";
    assert_eq!(codes(for_leak), vec!["TY206"]);

    let try_leak = "def f(x: int | None) -> int:\n    try:\n        if x is None:\n            raise ValueError(\"a\")\n    except ValueError:\n        pass\n    return x + 1\n";
    assert_eq!(codes(try_leak), vec!["TY206"]);

    let dict_leak = "def f(d: dict[str, int], xs: list[int]) -> int:\n    for i in xs:\n        d[\"k\"] = i\n    return d[\"k\"]\n";
    assert_eq!(codes(dict_leak), vec!["TY207"]);
}

#[test]
fn test_issue_23_24_25_loop_and_branch_invalidation()
{
    let l23 = concat!(
        "def f(x: int | None) -> int:\n    let total: int = 0\n    let i: int = 0\n",
        "    if x is None:\n        return 0\n",
        "    while i < 2:\n        total += x\n        x = None\n        i += 1\n    return total\n",
    );
    assert!(codes(l23).contains(&"TY206".to_string()));

    let nested_for = "def f(x: int | None, xs: list[int]) -> int:\n    if x is None:\n        return 0\n    if len(xs) > 0:\n        for i in xs:\n            x = None\n    return x + 1\n";
    assert_eq!(codes(nested_for), vec!["TY206"]);

    let unpack = "def g() -> tuple[None, int]:\n    return (None, 1)\ndef f(x: int | None, b: bool) -> int:\n    let y: int = 0\n    if x is None:\n        return 0\n    if b:\n        x, y = g()\n    return x + 1\n";
    assert_eq!(codes(unpack), vec!["TY206"]);

    let for_tgt = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    const ys: list[int | None] = [None]\n    for x in ys:\n        pass\n    return x + 1\n";
    assert_eq!(codes(for_tgt), vec!["TY206"]);

    let stale = "def f(x: int | None, b: bool) -> int:\n    if x is None:\n        return 0\n    if b:\n        x = None\n    else:\n        return 1\n    return x + 1\n";
    assert_eq!(codes(stale), vec!["TY206"]);
}

#[test]
fn test_issue_26_27_dict_pop_and_aug_assign()
{
    let pop_drop = "const d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    d.pop(\"k\")\n    print(d[\"k\"])\n";
    assert_eq!(codes(pop_drop), vec!["TY207"]);
    let clr_drop = "const d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    d.clear()\n    print(d[\"k\"])\n";
    assert_eq!(codes(clr_drop), vec!["TY207"]);

    assert_eq!(codes("const d: dict[str, int] = {}\nd[\"x\"] += 1\n"), vec!["TY207"]);
    assert_eq!(codes("const s: list[str] = [\"a\"]\ns[0] -= \"b\"\n"), vec!["TY204"]);
    assert!(codes("class A:\n    public n: int\n    def __init__(self) -> None:\n        self.n = 4\nconst a: A = A()\na.n /= 3\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_28_29_30_iterables_pow_and_float()
{
    assert_eq!(codes("const xs: list[int] = range(3)\n"), vec!["TY204"]);
    assert_eq!(codes("const d: dict[str, int] = {\"a\": 1}\nconst ks: list[str] = d.keys()\n"), vec!["TY204"]);
    assert_eq!(codes("const z: list[tuple[int, int]] = zip([1], [2])\n"), vec!["TY204"]);
    assert_eq!(codes("const g: list[int] = (x for x in [1, 2])\n"), vec!["TY204"]);
    assert!(!codes("const g = (x for x in [1, 2])\nprint(len(g))\n").is_empty());
    assert_ok_run("iss28_ok", "const r = range(3)\nprint(len(r), r[2], [x for x in zip([1], [2])])\n", &["3 2 [(1, 2)]"]);

    assert_eq!(codes("const n: int = 2 ** -1\n"), vec!["TY204"]);
    assert_ok_run("iss29_ok", "const n: int = 2 ** 3\nconst f: int | float = 2 ** -1\nprint(n, f)\n", &["8 0.5"]);

    let flt_isa = "def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n";
    assert!(!codes(flt_isa).is_empty());
    let flt_match = "def f(x: float) -> str:\n    match x:\n        case float():\n            return \"f\"\n    return \"i\"\n";
    assert_eq!(codes(flt_match), vec!["TY210"]);
}

#[test]
fn test_issue_31_32_invariance_and_definite_assignment()
{
    let td_cov = "type A = {\"x\": int}\ntype B = {\"x\": int | str}\nconst a: A = {\"x\": 1}\nconst b: B = a\n";
    assert_eq!(codes(td_cov), vec!["TY204"]);
    let if_cov = "interface H:\n    v: int | None\nclass A:\n    public v: int\n    def __init__(self) -> None:\n        self.v = 1\ndef clear(h: H) -> None:\n    h.v = None\nclear(A())\n";
    assert_eq!(codes(if_cov), vec!["TY204"]);
    let opt_hide = "type A = {\"id\": int}\ntype B = {\"id\": int, \"name\"?: str}\ntype C = {\"id\": int, \"name\": int}\nconst c: C = {\"id\": 1, \"name\": 5}\nconst a: A = c\nconst b: B = a\n";
    assert_eq!(codes(opt_hide), vec!["TY204"]);

    assert_eq!(codes("let x: int\nprint(x + 1)\n"), vec!["TY202"]);
    assert_eq!(codes("def f(b: bool) -> int:\n    if b:\n        let y: int = 1\n    return y\n"), vec!["TY202"]);
    assert_eq!(codes("for i in range(0):\n    pass\nprint(i)\n"), vec!["TY202"]);
}
