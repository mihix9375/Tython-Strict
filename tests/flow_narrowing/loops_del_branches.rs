//! Loop, `del`, branch, `nonlocal`, global, walrus, and sequence-unpacking regressions (#116–#228, wide audit).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes, err_msgs};
use tython::analysis::checker::check_source;
use tython::codegen::emit_python;

#[test]
fn test_issue_116_121_133_140_146_151_152_156_158()
{
    assert_ok_run("iss116", "def f(x: int | None) -> int:\n    try:\n        x = 1\n    except ValueError:\n        x = 2\n    return x\nprint(f(None))\n", &["1"]);
    let s121 = check_source("def f() -> int:\n    let x: int\n    return x\n", "m121.typy");
    assert!(s121.diagnostics.iter().any(|d| d.code == "TY202" && d.message == "Variable 'x' may be unbound"));
    assert_ok_run("iss133", "def f(x: float | None) -> float:\n    if x == 1:\n        return x\n    return 0.0\nprint(f(1.0))\n", &["1.0"]);
    assert_ok_run_no_ruff("iss140_w", "def f(c: bool) -> int:\n    while c:\n        return 1\n    else:\n        return 2\nprint(f(False))\n", &["2"]);
    assert_ok_run_no_ruff("iss140_f", "def f() -> int:\n    for _ in range(3):\n        return 1\n    else:\n        return 2\nprint(f())\n", &["1"]);
    assert!(codes("let f: dict[str, int] = {\"a\": 1}\nif \"a\" in f:\n    const k: list[int] = [f.pop(\"a\", 0) for _ in range(1)]\n    print(f[\"a\"])\n").contains(&"TY207".to_string()));
    assert!(codes("def f(c: bool) -> int:\n    let x: int = 0\n    while c:\n        del x\n        c = False\n    return x\n").contains(&"TY202".to_string()));
    assert!(codes("def f(xs: list[int]) -> int:\n    let x: int = 0\n    for _ in xs:\n        del x\n    return x\n").contains(&"TY202".to_string()));
    assert!(codes("class CM:\n    def __enter__(self) -> int:\n        return 1\n    def __exit__(self, *a: unknown) -> None:\n        pass\ndef f() -> int:\n    let x: int = 0\n    with CM():\n        del x\n    return x\n").contains(&"TY202".to_string()));
    assert!(codes("def f() -> int:\n    let x: int = 0\n    del x\n    del x\n    return 1\n").contains(&"TY202".to_string()));
    assert_ok_run("iss156_w", "def f() -> int:\n    let x: int | None = None\n    while True:\n        x = 1\n        break\n    return x\nprint(f())\n", &["1"]);
    assert_ok_run_no_ruff("iss156_f", "def f(xs: list[int]) -> int:\n    let x: int | None = None\n    for v in xs:\n        x = v\n    else:\n        x = 9\n    return x\nprint(f([]))\n", &["9"]);
    assert!(codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    g()\n    return x + 1\n").contains(&"TY206".to_string()));
}

#[test]
fn test_issue_184_190_191_192_193_197_213()
{
    assert!(codes("def f(xs: list[int], ys: list[int]) -> int:\n    for i in xs:\n        for j in ys:\n            pass\n        else:\n            break\n    else:\n        return 0\nprint(f([1], [2]))\n").contains(&"TY208".to_string()));
    assert!(codes("def f() -> int:\n    let x: int = 0\n    for i in range(2):\n        del x\n    return 1\nprint(f())\n").contains(&"TY202".to_string()));
    assert!(codes("def f() -> int:\n    let x: int = 0\n    let n: int = 0\n    while n < 2:\n        n += 1\n        del x\n    return 1\nprint(f())\n").contains(&"TY202".to_string()));
    assert!(codes("def f(c: bool) -> int:\n    let x: int = 0\n    let n: int = 0\n    while n < 3:\n        n += 1\n        if n == 1:\n            del x\n            continue\n        print(x)\n    return 1\nprint(f(True))\n").contains(&"TY202".to_string()));
    assert!(codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    def h() -> None:\n        g()\n    h()\n    return x + 1\nprint(f(1))\n").contains(&"TY206".to_string()));
    assert!(codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    for i in range(1):\n        g()\n    return x + 1\nprint(f(1))\n").contains(&"TY206".to_string()));
    assert!(codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    let h = g\n    h()\n    return x + 1\nprint(f(1))\n").contains(&"TY206".to_string()));
    assert!(codes("let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    clear()\n    return gx + 1\nprint(outer())\n").contains(&"TY206".to_string()));
    assert!(codes("def f(d: dict[str, int]) -> int:\n    if \"a\" in d and d.pop(\"a\") > 0:\n        return d[\"a\"]\n    return 0\nprint(f({\"a\": 1}))\n").contains(&"TY207".to_string()));
    assert!(codes("let e: dict[str, int] = {\"a\": 1}\nif \"a\" in e:\n    let x: int = e.pop(\"a\", 0) if True else 0\n    print(e[\"a\"])\n").contains(&"TY207".to_string()));
    assert_ok_run_no_ruff("iss213", "let Z: int = 1\ndef f() -> int:\n    for Z in range(2):\n        pass\n    return Z\nprint(f(), Z)\n", &["1 1"]);
    assert!(codes("for i in range(0):\n    pass\nprint(i)\n").contains(&"TY202".to_string()));
}

#[test]
fn test_issue_221_222_224_225_227_228()
{
    assert!(err_codes("const xs: list[int] = [1, 2]\nfor t in xs:\n    print(t)\nfor t in xs:\n    print(t + 1)\n").is_empty());
    assert!(err_codes("let n: int = 0\ndef g() -> int:\n    n += 1\n    for n in [1]:\n        pass\n    return n\nprint(g())\n").contains(&"TY202".to_string()));
    let c3 = "let Z: int = 1\ndef m() -> int:\n    if (Z := 5) > 1:\n        pass\n    return Z\nprint(m(), Z)\n";
    assert!(err_codes(c3).is_empty() && !emit_python(&check_source(c3, "repro.typy"), false).contains("global Z"));
    assert!(err_codes("def ok(x: int) -> bool:\n    return x > 0\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d and ok(d[k]):\n        return d[k]\n    return 0\nprint(f({\"a\": 1}, \"a\"))\n").is_empty());
    assert!(err_codes("def f(d: dict[str, int], k: str) -> int:\n    if k not in d or d.pop(k) < 0:\n        return 0\n    return d[k]\nprint(f({\"a\": 1}, \"a\"))\n").contains(&"TY207".to_string()));
    assert!(err_codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = 5\n    def h() -> None:\n        print(\"hi\")\n    h()\n    return x + 1\nprint(f(1))\n").is_empty());
    assert!(err_codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    let q = [g() for _ in range(1)]\n    return x + 1\nprint(f(1))\n").contains(&"TY206".to_string()));
    assert!(err_codes("let gx: int | None = 1\ndef set1() -> None:\n    gx = 1\ndef outer() -> int:\n    if gx is None:\n        return 0\n    set1()\n    return gx + 1\nprint(outer())\n").is_empty());
    assert!(err_codes("let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    let q = [clear() for _ in range(1)]\n    return gx + 1\nprint(outer())\n").contains(&"TY206".to_string()));
    assert!(err_codes("from typing import Callable\nlet gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef call(cb: Callable[[], None]) -> None:\n    cb()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    call(clear)\n    return gx + 1\nprint(outer())\n").contains(&"TY206".to_string()));
    assert!(err_codes("def f(xs: list[int]) -> int:\n    let x: int = 0\n    for i in xs:\n        del x\n        break\n    return x\nprint(f([1, 2]))\n").contains(&"TY202".to_string()));
    assert!(err_codes("def f(xs: list[int]) -> int:\n    let x: int = 0\n    def g() -> int:\n        return x\n    del x\n    return g()\nprint(f([1]))\n").contains(&"TY202".to_string()));
    assert!(err_codes("def f() -> None:\n    try:\n        raise ValueError(\"x\")\n    except ValueError as err:\n        pass\n    print(err)\nf()\n").contains(&"TY202".to_string()));
}

#[test]
fn loop_break_and_sequence_unpacking_audit()
{
    assert!(err_codes("let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef f(xs: list[int]) -> int:\n    if gx is None:\n        return 0\n    for x in xs:\n        if x == 1:\n            clear()\n            break\n    return gx + 1\n").contains(&"TY206".to_string()));
    assert!(err_codes("def f(d: dict[str, int], xs: list[int]) -> int:\n    if \"a\" in d:\n        for x in xs:\n            if x == 1:\n                d.pop(\"a\")\n                break\n        return d[\"a\"]\n    return 0\n").contains(&"TY207".to_string()));
    assert!(err_codes("let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef f(n: int) -> int:\n    if gx is None:\n        return 0\n    while n > 0:\n        clear()\n        break\n    return gx + 1\n").contains(&"TY206".to_string()));
    assert!(err_codes("def f(xs: list[int]) -> int:\n    let i: int = 0\n    for i in xs:\n        if i == 1:\n            del i\n            break\n    return i\n").contains(&"TY202".to_string()));
    assert!(err_codes("def f(x: int | None, xs: list[int]) -> int:\n    if x is None:\n        return 0\n    for v in xs:\n        if v == 1:\n            break\n    return x + 1\n").is_empty());
    assert!(err_codes("def f(xs: list[int]) -> int:\n    let y: int = 0\n    for v in xs:\n        if v == 1:\n            del y\n            break\n    else:\n        return y + 1\n    return 0\n").is_empty());
    assert!(err_codes("let gx: int | None = 1\ndef clr() -> int:\n    gx = None\n    return 1\ndef f() -> int:\n    const g = (clr() for _ in [1, 2])\n    if gx is None:\n        return 0\n    let a: int = 0\n    let b: int = 0\n    a, b = g\n    return gx + a + b\n").contains(&"TY206".to_string()));
    assert!(err_codes("from typing import Iterator\nlet gx: int | None = 1\nclass BadIt:\n    def __iter__(self) -> Iterator[int]:\n        gx = None\n        return iter([1, 2])\ndef f(it: BadIt) -> int:\n    if gx is None:\n        return 0\n    let a: int = 0\n    let b: int = 0\n    a, b = it\n    return gx + a + b\n").contains(&"TY206".to_string()));
    assert!(err_codes("def f() -> int:\n    let a: object = 0\n    let b: object = 0\n    a, b = 42\n    return 0\n").contains(&"TY204".to_string()));
    assert!(err_codes("def f(t: tuple[int, int] | None) -> int:\n    let a: object = 0\n    let b: object = 0\n    a, b = t\n    return 0\n").contains(&"TY206".to_string()));
    let ut = "def f(flag: bool) -> int:\n    const t = (1, \"x\") if flag else (2, None)\n    let a: int = 0\n    let b: str | None = None\n    a, b = t\n    return a + (len(b) if b is not None else 0)\n";
    assert!(err_codes(ut).is_empty(), "{:?}", err_msgs(ut));
}
