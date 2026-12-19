//! Exact reproduction tests for GitHub issues `#221`–`#230`.

use tython::analysis::checker::check_source;
use tython::codegen::emit_python;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter().filter(|d| d.severity == Severity::Error).map(|d| d.code.to_string()).collect()
}

#[test]
fn issue_221_reused_for_aug_and_walrus()
{
    let c1 = "const xs: list[int] = [1, 2]\nfor t in xs:\n    print(t)\nfor t in xs:\n    print(t + 1)\n";
    assert!(err_codes(c1).is_empty(), "c1: {:?}", err_codes(c1));

    let c2 = "let n: int = 0\ndef g() -> int:\n    n += 1\n    for n in [1]:\n        pass\n    return n\nprint(g())\n";
    assert!(err_codes(c2).contains(&"TY202".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "let Z: int = 1\ndef m() -> int:\n    if (Z := 5) > 1:\n        pass\n    return Z\nprint(m(), Z)\n";
    assert!(err_codes(c3).is_empty(), "c3: {:?}", err_codes(c3));
    let py = emit_python(&check_source(c3, "repro.typy"), false);
    assert!(!py.contains("global Z"), "codegen emitted global Z:\n{py}");
}

#[test]
fn issue_222_dict_key_narrowing_precision()
{
    let c1 = "def ok(x: int) -> bool:\n    return x > 0\ndef f(d: dict[str, int], k: str) -> int:\n    if k in d and ok(d[k]):\n        return d[k]\n    return 0\nprint(f({\"a\": 1}, \"a\"))\n";
    assert!(err_codes(c1).is_empty(), "c1: {:?}", err_codes(c1));

    let c2 = "def f(d: dict[str, int], k: str) -> int:\n    if k not in d or d.pop(k) < 0:\n        return 0\n    return d[k]\nprint(f({\"a\": 1}, \"a\"))\n";
    assert!(err_codes(c2).contains(&"TY207".to_string()), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_223_or_pattern_bool_guards()
{
    let c1 = "def f(x: object) -> str:\n    match x:\n        case (int() | str()) as v:\n            return f\"v={v!r}\"\n        case _:\n            return \"other\"\n";
    assert!(err_codes(c1).is_empty());
    let py1 = emit_python(&check_source(c1, "repro.typy"), false);
    assert!(py1.contains("not isinstance(v, bool)"), "py1:\n{py1}");

    let c2 = "def f(x: object) -> str:\n    match x:\n        case [int(a)] | [str(a)]:\n            return f\"a={a!r}\"\n        case _:\n            return \"other\"\n";
    assert!(err_codes(c2).is_empty());
    let py2 = emit_python(&check_source(c2, "repro.typy"), false);
    assert!(py2.contains("not isinstance(a, bool)"), "py2:\n{py2}");
}

#[test]
fn issue_224_nonlocal_narrowing_precision_and_comp()
{
    let c1 = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = 5\n    def h() -> None:\n        print(\"hi\")\n    h()\n    return x + 1\nprint(f(1))\n";
    assert!(err_codes(c1).is_empty(), "c1: {:?}", err_codes(c1));

    let c2 = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    let q = [g() for _ in range(1)]\n    return x + 1\nprint(f(1))\n";
    assert!(err_codes(c2).contains(&"TY206".to_string()), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_225_global_let_safe_writer_comp_callback()
{
    let c1 = "let gx: int | None = 1\ndef set1() -> None:\n    gx = 1\ndef outer() -> int:\n    if gx is None:\n        return 0\n    set1()\n    return gx + 1\nprint(outer())\n";
    assert!(err_codes(c1).is_empty(), "c1: {:?}", err_codes(c1));

    let c2 = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef outer() -> int:\n    if gx is None:\n        return 0\n    let q = [clear() for _ in range(1)]\n    return gx + 1\nprint(outer())\n";
    assert!(err_codes(c2).contains(&"TY206".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "from typing import Callable\nlet gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef call(cb: Callable[[], None]) -> None:\n    cb()\ndef outer() -> int:\n    if gx is None:\n        return 0\n    call(clear)\n    return gx + 1\nprint(outer())\n";
    assert!(err_codes(c3).contains(&"TY206".to_string()), "c3: {:?}", err_codes(c3));
}

#[test]
fn issue_226_dataclass_init_false_own_init()
{
    let src = "from dataclasses import dataclass, field\n@dataclass(init=False)\nclass A:\n    x: int\n    y: int = field(init=False)\n    def __init__(self) -> None:\n        self.x = 1\n        self.y = 2\nprint(A())\n";
    assert!(err_codes(src).is_empty(), "226: {:?}", err_codes(src));
}

#[test]
fn issue_227_del_break_and_closure_read()
{
    let c1 = "def f(xs: list[int]) -> int:\n    let x: int = 0\n    for i in xs:\n        del x\n        break\n    return x\nprint(f([1, 2]))\n";
    assert!(err_codes(c1).contains(&"TY202".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "def f(xs: list[int]) -> int:\n    let x: int = 0\n    def g() -> int:\n        return x\n    del x\n    return g()\nprint(f([1]))\n";
    assert!(err_codes(c2).contains(&"TY202".to_string()), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_228_except_as_not_hoisted()
{
    let src = "def f() -> None:\n    try:\n        raise ValueError(\"x\")\n    except ValueError as err:\n        pass\n    print(err)\nf()\n";
    assert!(err_codes(src).contains(&"TY202".to_string()), "228: {:?}", err_codes(src));
}

#[test]
fn issue_229_kw_only_import_and_duplicate()
{
    let c1 = "from dataclasses import dataclass\n@dataclass\nclass B:\n    x: int = 0\n    _: KW_ONLY\n    y: int\nprint(B(y=1))\n";
    assert!(err_codes(c1).contains(&"TY102".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "from dataclasses import dataclass, KW_ONLY\n@dataclass\nclass A:\n    _: KW_ONLY\n    a: int = 0\n    _2: KW_ONLY\n    b: int = 0\nprint(A())\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_230_replace_requires_init_var()
{
    let src = "from dataclasses import dataclass, InitVar, replace\n@dataclass\nclass A:\n    a: InitVar[int]\n    b: int = 0\n    def __post_init__(self, a: int) -> None:\n        self.b += a\nprint(replace(A(1)))\n";
    assert!(err_codes(src).contains(&"TY204".to_string()), "230: {:?}", err_codes(src));
}