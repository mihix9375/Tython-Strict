//! Regression tests for #267 (match guard/pattern subject mutations and `while` 0-iter test).

use crate::common::{assert_ok_run, err_codes, has_err};

#[test]
fn issue_267_match_guard_and_pattern_subject_mutations()
{
    let walrus_guard = concat!(
        "def f(x: int | None) -> int:\n",
        "    match x:\n",
        "        case int() if (x := None) is not None:\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
    );
    assert!(has_err(walrus_guard, "TY206"), "{:?}", err_codes(walrus_guard));

    let fn_guard = concat!(
        "let x: int | None = 3\n",
        "def w() -> bool:\n    x = None\n    return False\n",
        "def f() -> int:\n",
        "    match x:\n",
        "        case int() if w():\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
    );
    assert!(has_err(fn_guard, "TY206"), "{:?}", err_codes(fn_guard));

    let walrus_int_str = concat!(
        "def f(x: int | str) -> str:\n",
        "    match x:\n",
        "        case int() if (x := 42) < 0:\n            return \"neg\"\n",
        "        case str():\n            return x + \"a\"\n",
        "        case int():\n            return \"pos\"\n",
    );
    assert!(has_err(walrus_int_str, "TY204"), "{:?}", err_codes(walrus_int_str));

    let outer_let_guard = concat!(
        "def f() -> int:\n",
        "    let x: int | None = 3\n",
        "    def w() -> bool:\n        x = None\n        return False\n",
        "    match x:\n",
        "        case int() if w():\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
    );
    assert!(has_err(outer_let_guard, "TY206"), "{:?}", err_codes(outer_let_guard));
}

#[test]
fn issue_267_peripherals_bool_rebind_eq_while_and_positive()
{
    let guard_bool = concat!(
        "let x: int | None = 3\n",
        "class Flag:\n    def __bool__(self) -> bool:\n        x = None\n        return False\n",
        "def f() -> int:\n",
        "    match x:\n",
        "        case int() if Flag():\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
    );
    assert!(has_err(guard_bool, "TY206"), "{:?}", err_codes(guard_bool));

    let rebind_capture = concat!(
        "def f() -> int:\n",
        "    let y: int | None = 3\n",
        "    if y is None:\n        return 0\n",
        "    match None:\n",
        "        case y if False:\n            return 1\n",
        "        case _:\n            return y + 1\n",
    );
    assert!(has_err(rebind_capture, "TY206"), "{:?}", err_codes(rebind_capture));

    let seq_rebind = concat!(
        "def f(x: list[int] | None) -> int:\n",
        "    match x:\n",
        "        case [x] if False:\n            return 1\n",
        "        case list():\n            return len(x)\n",
        "        case None:\n            return 0\n",
    );
    assert!(!err_codes(seq_rebind).is_empty(), "{:?}", err_codes(seq_rebind));

    let eq_pat = concat!(
        "let x: int | None = 3\n",
        "class EqMut:\n    def __eq__(self, o: object) -> bool:\n        x = None\n        return False\n",
        "const C = EqMut()\n",
        "def f() -> int:\n",
        "    match x:\n",
        "        case C:\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
    );
    assert!(has_err(eq_pat, "TY206"), "{:?}", err_codes(eq_pat));

    let while_zero = concat!(
        "let g: int | None = 1\n",
        "def clear_and_stop() -> bool:\n    g = None\n    return False\n",
        "def f() -> int:\n",
        "    if g is None:\n        return 0\n",
        "    while clear_and_stop():\n        g = 5\n",
        "    return g + 1\n",
    );
    assert!(has_err(while_zero, "TY206"), "{:?}", err_codes(while_zero));

    let pure_ok = concat!(
        "def ok(n: int) -> bool:\n    return n > 10\n",
        "def f(x: int | None) -> int:\n",
        "    match x:\n",
        "        case int() if ok(x):\n            return 1\n",
        "        case int():\n            return x + 1\n",
        "        case None:\n            return 0\n",
        "print(f(3), f(20), f(None))\n",
    );
    assert_ok_run("iss267_ok", pure_ok, &["4 1 0"]);
}
