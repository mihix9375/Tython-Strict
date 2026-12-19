//! Regression tests for GitHub issues #64–#78.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};
use tython::analysis::checker::check_source;

#[test]
fn test_issue_64_65_66_print_init_return_and_except_target()
{
    assert_ok_run("iss64", "print(\"a\", end=\"\")\nprint(1, 2, sep=\"-\", flush=True)\n", &["a1-2"]);

    let init_ret = concat!(
        "class C:\n    x: int\n    def __init__(self, flag: bool) -> None:\n",
        "        self.x = 1\n        if flag:\n            return\n        self.x = 2\n",
        "print(C(True).x, C(False).x)\n",
    );
    assert_ok_run("iss65", init_ret, &["1 2"]);

    let exc_del = concat!(
        "def f() -> int:\n    let e: int = 1\n",
        "    try:\n        raise ValueError(\"x\")\n",
        "    except ValueError as e:\n        pass\n    return e\n",
    );
    assert!(codes(exc_del).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_67_68_69_70_escapes_parens_and_boundary_tuple()
{
    let fesc = "print(f\"\\x41\\u0042\\\\N{{SPACE}}\")\n";
    assert_ok_run_no_ruff("iss67", fesc, &["AB\\N{SPACE}"]);

    let besc = "const b: bytes = b\"\\u0041\"\nprint(len(b), b == b\"\\\\u0041\")\n";
    assert_ok_run_no_ruff("iss68", besc, &["6 True"]);

    let dict_u = "const a: dict[str, int] = {}\nconst b: dict[str, int] = {\"k\": 1}\nconst c: dict[str, int] = {**(a or b)}\nprint(c.get(\"k\"))\n";
    assert_ok_run_no_ruff("iss69_dict", dict_u, &["1"]);

    let bnd = concat!(
        "@boundary\ndef f(x: tuple[list[int]]) -> int:\n    return x[0][0]\n",
        "print(f(([7],)))\n",
    );
    assert_ok_run_no_ruff("iss70", bnd, &["7"]);

    let bnd_bad = "@boundary\ndef f(x: tuple[list[int]]) -> int:\n    return x[0][0]\nf(([1], [2]))\n";
    let res = check_source(bnd_bad, "iss70b.typy");
    assert!(!res.diagnostics.is_empty());
}

#[test]
fn test_issue_71_72_73_74_75_alias_with_args_and_call()
{
    assert!(codes("type U = dict[str, int] | U\nlet x: U = {\"a\": 1}\n").contains(&"TY102".to_string()));
    assert!(codes("with 5 as x:\n    print(x)\n").contains(&"TY204".to_string()));

    let with_re = concat!(
        "class CM:\n    def __enter__(self) -> str:\n        return \"ok\"\n",
        "    def __exit__(self, a: object, b: object, c: object) -> None:\n        pass\n",
        "def f() -> str:\n    let x: int | str = 1\n    if isinstance(x, int):\n",
        "        with CM() as x:\n            return x\n    return \"\"\n",
        "print(f())\n",
    );
    assert_ok_run_no_ruff("iss73", with_re, &["ok"]);

    let star_bad = "def f(a: int, b: str) -> str:\n    return b\nconst xs: list[str] = [\"a\", \"b\"]\nf(*xs)\n";
    assert!(codes(star_bad).contains(&"TY204".to_string()));

    let no_call = "class A:\n    pass\nconst a: A = A()\na()\n";
    assert!(codes(no_call).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_76_77_78_init_order_and_while_cond()
{
    let read_early = "class A:\n    x: int\n    def __init__(self) -> None:\n        const y: int = self.x\n        self.x = y\n";
    assert!(codes(read_early).contains(&"TY204".to_string()));

    let try_init = "class A:\n    x: int\n    def __init__(self) -> None:\n        try:\n            self.x = 1\n        except Exception:\n            pass\n";
    assert!(codes(try_init).contains(&"TY204".to_string()));

    let order = "def a() -> int:\n    return b()\nprint(a())\ndef b() -> int:\n    return 1\n";
    assert!(codes(order).contains(&"TY202".to_string()));

    let while_pop = concat!(
        "let d: dict[str, int] = {\"a\": 1}\nif \"a\" in d:\n",
        "    while d.pop(\"a\", 0) > 10:\n        pass\n    print(d[\"a\"])\n",
    );
    assert!(codes(while_pop).contains(&"TY207".to_string()));
}
