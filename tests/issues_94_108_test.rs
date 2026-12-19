//! Regression tests for GitHub issues #94–#108.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};

#[test]
fn test_issue_94_95_96_97_fstring_while_else_syntax_and_methods()
{
    let fdbg = "const n: int = 7\nprint(f\"{n=}\", f\"{n:\\\">4}\")\n";
    assert_ok_run_no_ruff("iss94", fdbg, &["n=7", "\"\"\"7"]);

    let we = "let n: int = 1\nwhile n > 0:\n    n -= 1\nelse:\n    print(\"done\")\n";
    assert_ok_run_no_ruff("iss95", we, &["done"]);

    let s96 = "const t: tuple[()] = ()\nprint(1.e2, t)\n";
    assert_ok_run_no_ruff("iss96", s96, &["100.0 ()"]);

    let s97 = concat!(
        "const d = {\"a\": 1} | {\"b\": 2}\n",
        "const da: dict[str, int] = {\"a\": 1}\n",
        "const db: dict[str, int] = {\"b\": 2}\n",
        "const dc: dict[str, int] = da | db\n",
        "const s: set[int] = {1, 2} - {2}\n",
        "print(\"7\".zfill(3), \"{}\".format(1), d[\"b\"], dc.get(\"b\"), len(s))\n",
    );
    assert_ok_run_no_ruff("iss97", s97, &["007 1 2 2 1"]);
}

#[test]
fn test_issue_98_99_100_101_102_103_scope_init_loops_narrow_cache_order()
{
    let s98 = "let n: int = 0\ndef f() -> int:\n    let acc: int = 0\n    for n in [1, 2]:\n        acc += n\n    return acc\nprint(f(), n)\n";
    assert_ok_run("iss98", s98, &["3 0"]);

    let s99 = concat!(
        "class Base:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n",
        "class Sub(Base):\n    public x: int\nprint(Sub(9).x)\n",
    );
    assert_ok_run("iss99", s99, &["9"]);

    let s100 = concat!(
        "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n",
        "    for i in [1, 2]:\n        x = i\n    return x\nprint(f(5))\n",
    );
    assert_ok_run("iss100", s100, &["2"]);

    let s101 = "def f(x: float | str) -> str:\n    if isinstance(x, (int, float)):\n        return str(x)\n    return x.upper()\nprint(f(\"ab\"))\n";
    assert_ok_run("iss101", s101, &["AB"]);

    let s102 = "from functools import cache\n@cache\ndef f(x: int) -> int:\n    return x * 2\nprint(f(3))\n";
    assert_ok_run("iss102", s102, &["6"]);

    let s103 = "def get() -> int:\n    return K\nconst K: int = 42\nprint(get())\n";
    assert_ok_run("iss103", s103, &["42"]);
}

#[test]
fn test_issue_104_105_106_107_108_super_del_alias_lambda_and_max()
{
    let s104 = "class A:\n    @staticmethod\n    def m() -> None:\n        super()\n";
    assert!(codes(s104).contains(&"TY204".to_string()));

    let s105 = "type U = {\"id\": int}\nconst u: U = {\"id\": 1}\ndel u[\"id\"]\nprint(u[\"id\"])\n";
    assert!(codes(s105).contains(&"TY207".to_string()));

    let s106 = concat!(
        "def drop(m: dict[str, int]) -> None:\n    m.pop(\"k\", 0)\n",
        "const d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    drop(d)\n    print(d[\"k\"])\n",
    );
    assert!(codes(s106).contains(&"TY207".to_string()));

    assert!(codes("const f = lambda a=1, b: b\n").contains(&"TY001".to_string()));
    assert!(codes("const m = max(\"a\", 2)\n").contains(&"TY204".to_string()));
}
