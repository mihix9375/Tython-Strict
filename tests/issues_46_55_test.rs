//! Regression tests covering Issues #46 through #55.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};

#[test]
fn test_issue_46_47_48_loop_ctrl_collisions_and_varargs()
{
    assert_eq!(codes("break\n"), vec!["TY204"]);
    assert_eq!(codes("def f() -> None:\n    continue\n"), vec!["TY204"]);

    assert_ok_run("iss47", "const Final: int = 2\nprint(Final)\n", &["2"]);

    let var_ok = concat!(
        "def f1(*args: int) -> int:\n    return len(args)\n",
        "def f2(**kw: int) -> int:\n    return len(kw)\n",
        "def f3(a: int, *rest: int) -> int:\n    return a + len(rest)\n",
        "print(f1(1, 2, 3), f2(a=1), f3(1, 2, 3))\n",
    );
    assert_ok_run("iss48", var_ok, &["3 1 3"]);
}

#[test]
fn test_issue_49_50_dataclass_defaults_inheritance_and_frozen()
{
    let dc_ok = concat!(
        "from dataclasses import dataclass\n",
        "@dataclass\nclass A:\n    public x: int\n",
        "@dataclass\nclass B(A):\n    public y: int = 2\n",
        "const b: B = B(10)\nprint(b.x, b.y)\n",
    );
    assert_ok_run("iss49", dc_ok, &["10 2"]);

    let dc_frozen = concat!(
        "from dataclasses import dataclass\n",
        "@dataclass(frozen=True)\nclass C:\n    public x: int\n",
        "const c: C = C(1)\nc.x = 2\n",
    );
    assert_eq!(codes(dc_frozen), vec!["TY204"]);
}

#[test]
fn test_issue_51_52_53_dict_loop_while_true_and_branch_const()
{
    let dict_for = "const d: dict[str, int] = {\"a\": 4}\nfor k in d:\n    print(d[k])\n";
    assert_ok_run("iss51", dict_for, &["4"]);

    let while_ret = "def f() -> int:\n    while True:\n        return 9\nprint(f())\n";
    assert_ok_run("iss52", while_ret, &["9"]);

    let if_const = concat!(
        "def f(b: bool) -> int:\n    if b:\n        const y: int = 1\n        return y\n",
        "    else:\n        const y: int = 2\n        return y\n",
        "print(f(True), f(False))\n",
    );
    assert_ok_run("iss53", if_const, &["1 2"]);
}

#[test]
fn test_issue_54_55_big_ints_and_numeric_unions()
{
    let big = concat!(
        "const A: int = 9223372036854775808\n",
        "const B: int = 0xFFFFFFFFFFFFFFFF\n",
        "const C: int = -9223372036854775808\n",
        "print(A, B, C)\n",
    );
    assert_ok_run("iss54", big, &["9223372036854775808 18446744073709551615 -9223372036854775808"]);

    let num_u = "def f(x: int | float) -> float:\n    return x + 1\nprint(f(1), f(2.5))\n";
    assert_ok_run_no_ruff("iss55", num_u, &["2 3.5"]);
}
