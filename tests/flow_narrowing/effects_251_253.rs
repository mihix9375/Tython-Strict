//! Verbatim regression tests for `#251` and `#252` (dict lambda/alias & nested global writer invalidation).

use crate::common::{err_codes, err_msgs};

#[test]
fn issue_251_dict_narrowing_lambda_and_alias()
{
    let r1 = "def f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        (lambda: d.pop(\"a\"))()\n        return d[\"a\"]\n    return 0\nprint(f({\"a\": 1}))\n";
    assert!(err_codes(r1).contains(&"TY207".to_string()), "r1: {:?}", err_msgs(r1));

    let r2 = "def f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        e.pop(\"a\")\n        return d[\"a\"]\n    return 0\nx: dict[str, int] = {\"a\": 1}\nprint(f(x, x))\n";
    assert!(err_codes(r2).contains(&"TY207".to_string()), "r2: {:?}", err_msgs(r2));

    let lam_var = "def f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        let g = lambda: d.pop(\"a\")\n        g()\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(lam_var).contains(&"TY207".to_string()), "lam_var: {:?}", err_msgs(lam_var));

    let helper_mut = "def mut(m: dict[str, int]) -> None:\n    m.pop(\"a\")\ndef f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        mut(e)\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(helper_mut).contains(&"TY207".to_string()), "helper_mut: {:?}", err_msgs(helper_mut));

    let global_mut = "let g: dict[str, int] = {\"a\": 1}\ndef clear_g() -> None:\n    g.pop(\"a\")\ndef f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        clear_g()\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(global_mut).contains(&"TY207".to_string()), "global_mut: {:?}", err_msgs(global_mut));

    let e_clear = "def f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        e.clear()\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(e_clear).contains(&"TY207".to_string()), "e_clear: {:?}", err_msgs(e_clear));

    let e_popitem = "def f(d: dict[str, int], e: dict[str, int]) -> int:\n    if \"a\" in d:\n        e.popitem()\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(e_popitem).contains(&"TY207".to_string()), "e_popitem: {:?}", err_msgs(e_popitem));

    let sort_key = "def f(d: dict[str, int], xs: list[int]) -> int:\n    if \"a\" in d:\n        xs.sort(key=lambda _: d.pop(\"a\"))\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(sort_key).contains(&"TY207".to_string()), "sort_key: {:?}", err_msgs(sort_key));

    let ok_222 = "def ok(x: int) -> bool:\n    return x > 0\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d and ok(d[k]):\n        return d[k]\n    return 0\nprint(f({\"a\": 1}, \"a\"))\n";
    assert!(err_codes(ok_222).is_empty(), "ok_222: {:?}", err_msgs(ok_222));
}

#[test]
fn issue_252_module_let_narrowing_nested_writer()
{
    let r = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner() -> None:\n        clear()\n    inner()\n    return gx + 1\nprint(outer())\n";
    assert!(err_codes(r).contains(&"TY206".to_string()), "r: {:?}", err_msgs(r));

    let chained = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner2() -> None:\n        clear()\n    def inner1() -> None:\n        inner2()\n    inner1()\n    return gx + 1\n";
    assert!(err_codes(chained).contains(&"TY206".to_string()), "chained: {:?}", err_msgs(chained));

    let cb = "from typing import Callable\nlet gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef call(cb: Callable[[], None]) -> None:\n    cb()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner() -> None:\n        clear()\n    call(inner)\n    return gx + 1\n";
    assert!(err_codes(cb).contains(&"TY206".to_string()), "cb: {:?}", err_msgs(cb));

    let direct_w = "let gx: int | None = 1\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner() -> None:\n        gx = None\n    inner()\n    return gx + 1\n";
    assert!(err_codes(direct_w).contains(&"TY206".to_string()), "direct_w: {:?}", err_msgs(direct_w));

    let lam_cb = "from typing import Callable\nlet gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef call(cb: Callable[[], None]) -> None:\n    cb()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    call(lambda: clear())\n    return gx + 1\n";
    assert!(err_codes(lam_cb).contains(&"TY206".to_string()), "lam_cb: {:?}", err_msgs(lam_cb));

    let safe_nested = "let gx: int | None = 1\ndef set1() -> None:\n    gx = 1\ndef outer() -> int:\n    if gx is None:\n        return 0\n    def inner() -> None:\n        set1()\n    inner()\n    return gx + 1\nprint(outer())\n";
    assert!(err_codes(safe_nested).is_empty(), "safe_nested: {:?}", err_msgs(safe_nested));

    let ok_224 = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = 5\n    def h() -> None:\n        print(\"hi\")\n    h()\n    return x + 1\nprint(f(1))\n";
    assert!(err_codes(ok_224).is_empty(), "ok_224: {:?}", err_msgs(ok_224));
}
