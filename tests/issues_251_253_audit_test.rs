//! Soundness and regression tests from the Carbon audit of `#251`–`#253` (`fdc5028`).

use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "audit.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code.to_string())
        .collect()
}

fn err_msgs(src: &str) -> Vec<(String, String)>
{
    check_source(src, "audit.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code.to_string(), d.message))
        .collect()
}

#[test]
fn audit_a1_a2_a3_dict_boolop_with_try_gen_prop()
{
    let a1 = "def f(d: dict[str, int], flag: bool) -> int:\n    if \"a\" in d:\n        const _ = flag and d.pop(\"a\") > 0\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a1).contains(&"TY207".to_string()), "a1: {:?}", err_msgs(a1));

    let a2_with = "class CM:\n    def __enter__(self) -> int:\n        return 0\n    def __exit__(self, *a: object) -> None:\n        pass\ndef f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        with CM():\n            e.pop(\"a\")\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a2_with).contains(&"TY207".to_string()), "a2_with: {:?}", err_msgs(a2_with));

    let a2_try = "def mut_and_raise(m: dict[str, int]) -> None:\n    m.pop(\"a\")\n    raise ValueError(\"boom\")\ndef f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        try:\n            mut_and_raise(d)\n        except ValueError:\n            return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a2_try).contains(&"TY207".to_string()), "a2_try: {:?}", err_msgs(a2_try));

    let a3_gen = "def f(d: dict[str, int]) -> int:\n    const gen = (d.pop(\"a\", 0) for _ in [1])\n    if \"a\" in d:\n        list(gen)\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a3_gen).contains(&"TY207".to_string()), "a3_gen: {:?}", err_msgs(a3_gen));

    let a3_prop = "class Popper:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    @property\n    def val(self) -> int:\n        return self.d.pop(\"a\", 0)\ndef f(d: dict[str, int], p: Popper) -> int:\n    if \"a\" in d:\n        const _ = p.val\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a3_prop).contains(&"TY207".to_string()), "a3_prop: {:?}", err_msgs(a3_prop));

    let a3_pure_prop = "class Box:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    @property\n    def val(self) -> int:\n        return self.v\ndef f(d: dict[str, int], b: Box) -> int:\n    if \"a\" in d:\n        const _ = b.val\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a3_pure_prop).is_empty(), "a3_pure_prop: {:?}", err_msgs(a3_pure_prop));
}

#[test]
fn audit_a4_a5_defarg_and_match_guard()
{
    let a4 = "def mut(m: dict[str, int]) -> None:\n    def inner(_x: int = m.pop(\"a\", 0)) -> None:\n        pass\ndef f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        mut(e)\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(a4).contains(&"TY207".to_string()), "a4: {:?}", err_msgs(a4));

    let a5 = "class Popper:\n    d: dict[str, int]\n    def __init__(self, d: dict[str, int]) -> None:\n        self.d = d\n    def get(self) -> bool:\n        self.d.pop(\"a\", 0)\n        return True\ndef f(d: dict[str, int], p: Popper) -> int:\n    match 1:\n        case _ if \"a\" in d and p.get():\n            return d[\"a\"]\n        case _:\n            return 0\n";
    assert!(err_codes(a5).contains(&"TY207".to_string()), "a5: {:?}", err_msgs(a5));

    let a5_ok = "def ok(x: int) -> bool:\n    return x > 0\ndef f(d: dict[str, int], k: str) -> int:\n    match 1:\n        case _ if k in d and ok(d[k]):\n            return d[k]\n        case _:\n            return 0\n";
    assert!(err_codes(a5_ok).is_empty(), "a5_ok: {:?}", err_msgs(a5_ok));
}

#[test]
fn audit_b1_b2_b3_b4_b5_closure_and_global_invalidation()
{
    let b1_and = "let gx: int | None = 1\ndef clear() -> bool:\n    gx = None\n    return True\ndef f() -> int:\n    if gx is not None and clear():\n        return gx + 1\n    return 0\n";
    assert!(err_codes(b1_and).contains(&"TY206".to_string()), "b1_and: {:?}", err_msgs(b1_and));

    let b1_tern = "let gx: int | None = 1\ndef clear() -> bool:\n    gx = None\n    return True\ndef f() -> int:\n    if gx is None:\n        return 0\n    const _ = clear() if True else False\n    return gx + 1\n";
    assert!(err_codes(b1_tern).contains(&"TY206".to_string()), "b1_tern: {:?}", err_msgs(b1_tern));

    let b1_expr = "let gx: int | None = 1\ndef clear() -> bool:\n    gx = None\n    return True\ndef f() -> int:\n    if gx is None:\n        return 0\n    const _ = True and clear()\n    return gx + 1\n";
    assert!(err_codes(b1_expr).contains(&"TY206".to_string()), "b1_expr: {:?}", err_msgs(b1_expr));

    let b2_nest2 = "def outer(x: int | None) -> int:\n    if x is None:\n        return 0\n    def mid() -> None:\n        def leaf() -> None:\n            nonlocal x\n            x = None\n        leaf()\n    mid()\n    return x + 1\n";
    assert!(err_codes(b2_nest2).contains(&"TY206".to_string()), "b2_nest2: {:?}", err_msgs(b2_nest2));

    let b2_same = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner() -> None:\n        clear()\n    def other() -> None:\n        def inner() -> None:\n            pass\n        inner()\n    inner()\n    return gx + 1\n";
    assert!(err_codes(b2_same).contains(&"TY206".to_string()), "b2_same: {:?}", err_msgs(b2_same));

    let b3_ctor = "let gx: int | None = 1\nclass C:\n    def __init__(self) -> None:\n        gx = None\ndef helper() -> None:\n    C()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    helper()\n    return gx + 1\n";
    assert!(err_codes(b3_ctor).contains(&"TY206".to_string()), "b3_ctor: {:?}", err_msgs(b3_ctor));

    let b3_inh = "let gx: int | None = 1\nclass Base:\n    def clear(self) -> None:\n        gx = None\nclass Sub(Base):\n    pass\ndef outer(s: Sub) -> int:\n    if gx is None:\n        return 0\n    s.clear()\n    return gx + 1\n";
    assert!(err_codes(b3_inh).contains(&"TY206".to_string()), "b3_inh: {:?}", err_msgs(b3_inh));

    let b3_list_cb = "from typing import Callable\nlet gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef call_first(cbs: list[Callable[[], None]]) -> None:\n    cbs[0]()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    call_first([clear])\n    return gx + 1\n";
    assert!(err_codes(b3_list_cb).contains(&"TY206".to_string()), "b3_list_cb: {:?}", err_msgs(b3_list_cb));

    let b4_gwal = "let gx: int | None = 1\ndef clear() -> None:\n    global gx\n    const _ = (gx := None)\ndef outer() -> int:\n    if gx is None:\n        return 0\n    clear()\n    return gx + 1\n";
    assert!(err_codes(b4_gwal).contains(&"TY206".to_string()), "b4_gwal: {:?}", err_msgs(b4_gwal));

    let b4_nwal = "def outer(x: int | None) -> int:\n    if x is None:\n        return 0\n    def clear() -> None:\n        nonlocal x\n        const _ = (x := None)\n    clear()\n    return x + 1\n";
    assert!(err_codes(b4_nwal).contains(&"TY206".to_string()), "b4_nwal: {:?}", err_msgs(b4_nwal));

    let b5_fp = "class Point:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\ndef f(v: int | None) -> int:\n    if v is None:\n        return 0\n    def unused_reset() -> None:\n        nonlocal v\n        v = None\n    def make_pt() -> Point:\n        return Point(1)\n    const _ = make_pt()\n    return v + 1\n";
    assert!(err_codes(b5_fp).is_empty(), "b5_fp: {:?}", err_msgs(b5_fp));
}

#[test]
fn audit_c1_c2_c3_object_semantics_and_diagnostics()
{
    let c1_obj = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef f(x: object, y: object) -> list[object]:\n    if x is not None and y is not None:\n        return srt([x, y])\n    return []\n";
    let ms1 = err_msgs(c1_obj);
    assert!(ms1.iter().any(|(c, m)| c == "TY204" && m.contains("'object'")), "c1_obj: {ms1:?}");

    let c1_unk = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nconst ys: list[unknown] = [1, \"a\"]\nprint(srt(ys))\n";
    let ms2 = err_msgs(c1_unk);
    assert!(ms2.iter().any(|(c, m)| c == "TY204" && m.contains("'unknown'")), "c1_unk: {ms2:?}");

    let c2 = "def f(flag: bool) -> object:\n    if flag:\n        return\n    return 1\n";
    assert!(err_codes(c2).is_empty(), "c2: {:?}", err_msgs(c2));

    let c3 = "def f(x: object) -> None:\n    if isinstance(x, int):\n        print(x + 1)\n    print(sorted([x]))\n";
    let ms3 = err_msgs(c3);
    assert!(ms3.iter().any(|(c, m)| c == "TY204" && m.contains("'object'") && !m.contains("unknown")), "c3: {ms3:?}");
}
