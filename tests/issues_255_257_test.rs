//! Exact reproduction and regression tests for GitHub issues `#255`, `#256`, and `#257`.

use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code.to_string())
        .collect()
}

fn err_msgs(src: &str) -> Vec<(String, String)>
{
    check_source(src, "repro.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code.to_string(), d.message))
        .collect()
}

#[test]
fn issue_255_dict_narrowing_safe_calls()
{
    let r1 = "class P:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const p = P(1)\n        print(p.x)\n        return d[k]\n    return 0\n";
    assert!(err_codes(r1).is_empty(), "r1: {:?}", err_msgs(r1));

    let r1_dc = "from dataclasses import dataclass\n@dataclass\nclass P:\n    x: int\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const p = P(1)\n        print(p.x)\n        return d[k]\n    return 0\n";
    assert!(err_codes(r1_dc).is_empty(), "r1_dc: {:?}", err_msgs(r1_dc));

    let r1_empty = "class Empty:\n    pass\nclass MyErr(Exception):\n    pass\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const _e = Empty()\n        const _m = MyErr(\"x\")\n        return d[k]\n    return 0\n";
    assert!(err_codes(r1_empty).is_empty(), "r1_empty: {:?}", err_msgs(r1_empty));

    let r1_evil = "let g: dict[str, int] = {\"a\": 1}\nclass Evil:\n    def __init__(self) -> None:\n        g.pop(\"a\")\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const _e = Evil()\n        return d[k]\n    return 0\n";
    assert!(err_codes(r1_evil).contains(&"TY207".to_string()), "r1_evil: {:?}", err_msgs(r1_evil));

    let r2 = "def f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        print(sum([1, 2]))\n        print(list(reversed([1, 2])))\n        const _r = reversed([1, 2])\n        print(list(enumerate([1, 2])))\n        return d[k]\n    return 0\n";
    assert!(err_codes(r2).is_empty(), "r2: {:?}", err_msgs(r2));

    let r3 = "def f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const e: dict[int, int] = {1: 1}\n        e.pop(1)\n        return d[k]\n    return 0\n";
    assert!(err_codes(r3).is_empty(), "r3: {:?}", err_msgs(r3));

    let r3_del = "def f(d: dict[str, int], k: str) -> int:\n    if k in d:\n        const e: dict[int, int] = {1: 1}\n        del e[1]\n        return d[k]\n    return 0\n";
    assert!(err_codes(r3_del).is_empty(), "r3_del: {:?}", err_msgs(r3_del));

    let r3_same = "def f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        e.pop(\"a\")\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(r3_same).contains(&"TY207".to_string()), "r3_same: {:?}", err_msgs(r3_same));
}

#[test]
fn issue_256_ternary_and_boolop_none_recheck()
{
    let r1 = "def f(o: int | None) -> int:\n    if o is None:\n        return 0\n    print(o if o is not None else 0)\n    return o + 1\n";
    assert!(err_codes(r1).is_empty(), "r1: {:?}", err_msgs(r1));

    let r2 = "def f(o: int | None) -> int:\n    if o is None:\n        return 0\n    print(0 if o is None else o)\n    return o + 1\n";
    assert!(err_codes(r2).is_empty(), "r2: {:?}", err_msgs(r2));

    let const_bool = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    const o: int | None = x\n    if o is None:\n        return 0\n    print(o if o is not None else 0)\n    print((o is None) and True)\n    return o + 1\n";
    assert!(err_codes(const_bool).is_empty(), "const_bool: {:?}", err_msgs(const_bool));

    let mut_tern = "let gx: int | None = 1\ndef clear() -> bool:\n    gx = None\n    return True\ndef f() -> int:\n    if gx is None:\n        return 0\n    const _ = clear() if True else False\n    return gx + 1\n";
    assert!(err_codes(mut_tern).contains(&"TY206".to_string()), "mut_tern: {:?}", err_msgs(mut_tern));
}

#[test]
fn issue_257_implicit_calls_invalidation()
{
    let add = "let gx: int | None = 1\nclass P:\n    def __add__(self, o: int) -> int:\n        gx = None\n        return 1\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(p + 1)\n    return gx + 1\n";
    assert!(err_codes(add).contains(&"TY206".to_string()), "add: {:?}", err_msgs(add));

    let fstr = "let gx: int | None = 1\nclass P:\n    def __str__(self) -> str:\n        gx = None\n        return \"p\"\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(f\"{p}\")\n    return gx + 1\n";
    assert!(err_codes(fstr).contains(&"TY206".to_string()), "fstr: {:?}", err_msgs(fstr));

    let iter_c = "from typing import Iterator\nlet gx: int | None = 1\nclass P:\n    def __iter__(self) -> Iterator[int]:\n        gx = None\n        return iter([1])\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    for x in p:\n        print(x)\n    return gx + 1\n";
    assert!(err_codes(iter_c).contains(&"TY206".to_string()), "iter_c: {:?}", err_msgs(iter_c));

    let deco = "from typing import Callable\nlet gx: int | None = 1\ndef deco(fn: Callable[[], None]) -> Callable[[], None]:\n    gx = None\n    return fn\ndef outer() -> int:\n    if gx is None:\n        return 0\n    @deco\n    def h() -> None:\n        pass\n    return gx + 1\n";
    assert!(err_codes(deco).contains(&"TY206".to_string()), "deco: {:?}", err_msgs(deco));

    let extra = [
        ("getitem", "let gx: int | None = 1\nclass P:\n    def __getitem__(self, i: int) -> int:\n        gx = None\n        return i\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(p[0])\n    return gx + 1\n"),
        ("lt", "let gx: int | None = 1\nclass P:\n    def __lt__(self, o: int) -> bool:\n        gx = None\n        return True\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(p < 1)\n    return gx + 1\n"),
        ("neg", "let gx: int | None = 1\nclass P:\n    def __neg__(self) -> int:\n        gx = None\n        return 0\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(-p)\n    return gx + 1\n"),
        ("contains", "let gx: int | None = 1\nclass P:\n    def __contains__(self, x: int) -> bool:\n        gx = None\n        return True\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    print(1 in p)\n    return gx + 1\n"),
        ("bool", "let gx: int | None = 1\nclass P:\n    def __bool__(self) -> bool:\n        gx = None\n        return True\ndef outer(p: P) -> int:\n    if gx is None:\n        return 0\n    if p:\n        pass\n    return gx + 1\n"),
    ];
    for (name, src) in extra { assert!(err_codes(src).contains(&"TY206".to_string()), "{name}: {:?}", err_msgs(src)); }

    let dict_ops = [
        ("d_add", "class P:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    def __add__(self, o: int) -> int:\n        self.d.pop(\"a\", 0)\n        return o\ndef f(d: dict[str, int], p: P) -> int:\n    if \"a\" in d:\n        print(p + 1)\n        return d[\"a\"]\n    return 0\n"),
        ("d_get", "class P:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    def __getitem__(self, i: int) -> int:\n        self.d.pop(\"a\", 0)\n        return i\ndef f(d: dict[str, int], p: P) -> int:\n    if \"a\" in d:\n        print(p[0])\n        return d[\"a\"]\n    return 0\n"),
        ("d_fstr", "class P:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    def __str__(self) -> str:\n        self.d.pop(\"a\", 0)\n        return \"p\"\ndef f(d: dict[str, int], p: P) -> int:\n    if \"a\" in d:\n        print(f\"{p}\")\n        return d[\"a\"]\n    return 0\n"),
        ("d_iter", "from typing import Iterator\nclass P:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    def __iter__(self) -> Iterator[int]:\n        self.d.pop(\"a\", 0)\n        return iter([1])\ndef f(d: dict[str, int], p: P) -> int:\n    if \"a\" in d:\n        for x in p:\n            print(x)\n        return d[\"a\"]\n    return 0\n"),
        ("d_deco", "from typing import Callable\nlet g: dict[str, int] = {\"a\": 1}\ndef deco(fn: Callable[[], None]) -> Callable[[], None]:\n    g.pop(\"a\", 0)\n    return fn\ndef f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        @deco\n        def h() -> None:\n            pass\n        return d[\"a\"]\n    return 0\n"),
    ];
    for (name, src) in dict_ops { assert!(err_codes(src).contains(&"TY207".to_string()), "{name}: {:?}", err_msgs(src)); }

    let pure_ok = "from dataclasses import dataclass\nfrom typing import Callable\nlet gx: int | None = 1\n@dataclass\nclass P:\n    x: int\ndef id_deco(fn: Callable[[], None]) -> Callable[[], None]:\n    return fn\ndef outer(a: P, b: P) -> int:\n    if gx is None:\n        return 0\n    print(a == b, f\"{a}\")\n    @id_deco\n    def h() -> None:\n        pass\n    return gx + 1\n";
    assert!(err_codes(pure_ok).is_empty(), "pure_ok: {:?}", err_msgs(pure_ok));
}
