//! Exact reproduction and regression tests for GitHub issues `#260`, `#261`, and `#262`.

mod common;

use common::assert_ok_run_no_ruff;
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
fn issue_260_dict_pop_and_get_expected_type()
{
    let r1 = "def f(d: dict[str, list[int]]) -> list[int]:\n    return d.pop(\"z\", [])\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_r1", r1, &["[]"]);

    let r2 = "def f(d: dict[str, list[float]]) -> list[float]:\n    return d.pop(\"z\", [1, 2])\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_r2", r2, &["[1, 2]"]);

    let r3 = "from typing import Callable\ndef f(d: dict[str, Callable[[int], int]]) -> int:\n    return d.pop(\"z\", lambda x: x + 1)(2)\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_r3", r3, &["3"]);

    let tern = "def f(d: dict[str, list[int]], b: bool) -> list[int]:\n    return d.pop(\"z\", [] if b else [1])\nprint(f({}, True), f({}, False))\n";
    assert_ok_run_no_ruff("i260_tern", tern, &["[] [1]"]);

    let get_empty = "def f(d: dict[str, list[int]]) -> list[int]:\n    return d.get(\"z\", [])\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_get", get_empty, &["[]"]);

    let pop_none = "def f(d: dict[str, int]) -> int | None:\n    return d.pop(\"z\", None)\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_none", pop_none, &["None"]);

    let pop_dict = "def f(d: dict[str, dict[str, int]]) -> dict[str, int]:\n    return d.pop(\"z\", {})\nprint(f({}))\n";
    assert_ok_run_no_ruff("i260_dict", pop_dict, &["{}"]);

    let pop_set = "def f(d: dict[str, set[int]]) -> set[int]:\n    return d.pop(\"z\", set())\nprint(len(f({})))\n";
    assert_ok_run_no_ruff("i260_set", pop_set, &["0"]);
}

#[test]
fn issue_261_nested_function_outer_let_invalidation()
{
    let r1 = "def f(v0: int | float | str) -> str:\n    let v: int | float | str = v0\n    def g() -> None:\n        v = 1\n    if isinstance(v, int):\n        return \"i\"\n    g()\n    if isinstance(v, float):\n        return \"f\"\n    return v.upper()\n";
    assert!(!err_codes(r1).is_empty(), "r1: {:?}", err_msgs(r1));

    let r2 = "def f(v0: int | None) -> int:\n    let v: int | None = v0\n    def g() -> None:\n        v = None\n    if v is None:\n        return 0\n    g()\n    return v + 1\n";
    assert!(err_codes(r2).contains(&"TY206".to_string()), "r2: {:?}", err_msgs(r2));

    let alias = "def f(v0: int | None) -> int:\n    let v: int | None = v0\n    def g() -> None:\n        v = None\n    const h = g\n    if v is None:\n        return 0\n    h()\n    return v + 1\n";
    assert!(err_codes(alias).contains(&"TY206".to_string()), "alias: {:?}", err_msgs(alias));

    let cond = "def f(v0: int | None) -> int:\n    let v: int | None = v0\n    def g() -> bool:\n        v = None\n        return True\n    if v is None:\n        return 0\n    if g():\n        pass\n    return v + 1\n";
    assert!(err_codes(cond).contains(&"TY206".to_string()), "cond: {:?}", err_msgs(cond));

    let deep = "def f(v0: int | None) -> int:\n    let v: int | None = v0\n    def g2() -> None:\n        v = None\n    def g1() -> None:\n        g2()\n    if v is None:\n        return 0\n    g1()\n    return v + 1\n";
    assert!(err_codes(deep).contains(&"TY206".to_string()), "deep: {:?}", err_msgs(deep));

    let safe = "def f(v0: int | None) -> int:\n    let v: int | None = v0\n    def h() -> None:\n        print(\"hi\")\n    if v is None:\n        return 0\n    h()\n    return v + 1\nprint(f(1))\n";
    assert_ok_run_no_ruff("i261_safe", safe, &["2"]);
}

#[test]
fn issue_262_implicit_hash_repr_eq_delitem()
{
    let cases = [
        ("dict_lit", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    const _s = {c: 1}\n    return g + 1\n"),
        ("set_lit", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    const _s = {c}\n    return g + 1\n"),
        ("set_comp", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    const _s = {x for x in [c]}\n    return g + 1\n"),
        ("set_ctor", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    const _s = set([c])\n    return g + 1\n"),
        ("set_add", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    let s: set[C] = set()\n    if g is None:\n        return 0\n    s.add(c)\n    return g + 1\n"),
        ("in_dict", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C, d: dict[C, int]) -> int:\n    if g is None:\n        return 0\n    print(c in d)\n    return g + 1\n"),
        ("dict_set", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C, d: dict[C, int]) -> int:\n    if g is None:\n        return 0\n    d[c] = 1\n    return g + 1\n"),
        ("dict_get", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C, d: dict[C, int]) -> int:\n    if g is None:\n        return 0\n    print(d.get(c))\n    return g + 1\n"),
        ("print_list", "let g: int | None = 1\nclass C:\n    def __repr__(self) -> str:\n        g = None\n        return \"c\"\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print([c])\n    return g + 1\n"),
        ("print_tup", "let g: int | None = 1\nclass C:\n    def __repr__(self) -> str:\n        g = None\n        return \"c\"\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print((c, 1))\n    return g + 1\n"),
        ("str_list", "let g: int | None = 1\nclass C:\n    def __repr__(self) -> str:\n        g = None\n        return \"c\"\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print(str([c]))\n    return g + 1\n"),
        ("fstr_list", "let g: int | None = 1\nclass C:\n    def __repr__(self) -> str:\n        g = None\n        return \"c\"\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print(f\"{[c]}\")\n    return g + 1\n"),
        ("str_fmt", "let g: int | None = 1\nclass C:\n    def __repr__(self) -> str:\n        g = None\n        return \"c\"\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print(\"{}\".format(c))\n    return g + 1\n"),
        ("list_idx", "let g: int | None = 1\nclass C:\n    def __eq__(self, o: object) -> bool:\n        g = None\n        return True\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print([C()].index(c))\n    return g + 1\n"),
        ("list_eq", "let g: int | None = 1\nclass C:\n    def __eq__(self, o: object) -> bool:\n        g = None\n        return True\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    print([c] == [C()])\n    return g + 1\n"),
        ("delitem", "let g: int | None = 1\nclass C:\n    def __delitem__(self, k: int) -> None:\n        g = None\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    del c[0]\n    return g + 1\n"),
    ];
    for (name, src) in cases
    {
        assert!(err_codes(src).contains(&"TY206".to_string()), "{name}: {:?}", err_msgs(src));
    }

    let ok_dc = "from dataclasses import dataclass\nlet g: int | None = 1\n@dataclass(frozen=True)\nclass P:\n    x: int\ndef f(p: P) -> int:\n    if g is None:\n        return 0\n    print([p], {p: 1}, [p] == [P(1)])\n    return g + 1\nprint(f(P(1)))\n";
    assert!(err_codes(ok_dc).is_empty(), "ok_dc: {:?}", err_msgs(ok_dc));
}
