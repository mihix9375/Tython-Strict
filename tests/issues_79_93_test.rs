//! Regression tests for GitHub issues #79–#93.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};

#[test]
fn test_issue_79_80_81_82_83_cmp_for_finally_match_and_invariance()
{
    let flt_cmp = "def f(x: float, xs: list[int]) -> int:\n    if x == 1:\n        return xs[x]\n    return 0\n";
    assert!(codes(flt_cmp).contains(&"TY204".to_string()));

    let for_sub = "const xs: list[int] = [1]\nfor xs[0] in [\"bad\"]:\n    pass\n";
    assert!(codes(for_sub).contains(&"TY204".to_string()));

    let fin_del = "def f() -> int:\n    let x: int = 1\n    try:\n        pass\n    finally:\n        del x\n    return x\n";
    assert!(codes(fin_del).contains(&"TY202".to_string()));

    let no_match_args = concat!(
        "class P:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n",
        "match P(1):\n    case P(v):\n        print(v)\n",
    );
    assert!(codes(no_match_args).contains(&"TY204".to_string()));

    let inv = concat!(
        "def cp[T](a: list[T], b: list[T]) -> None:\n    pass\n",
        "const li: list[int] = [1]\nconst lf: list[float] = [1.0]\ncp(li, lf)\n",
    );
    assert!(codes(inv).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_84_85_86_87_builtins_init_and_dataclass()
{
    assert!(codes("print(sorted([2, \"a\"]))\n").contains(&"TY204".to_string()));
    assert!(codes("const b: bool = 1 in \"abc\"\n").contains(&"TY204".to_string()));
    assert!(codes("const b: bool = issubclass(1, int)\n").contains(&"TY204".to_string()));

    let bad_init = "class A:\n    def __init__(self) -> int:\n        return 1\nA()\n";
    assert!(codes(bad_init).contains(&"TY204".to_string()));

    let dc_ord = "from dataclasses import dataclass\n@dataclass\nclass A:\n    x: int = 1\n    y: int\n";
    assert!(codes(dc_ord).contains(&"TY204".to_string()));

    let dc_alias = "from dataclasses import dataclass as dc\n@dataclass\nclass A:\n    x: int\n";
    assert!(codes(dc_alias).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_88_89_90_91_92_93_open_field_subclass_generics_callable_lambda()
{
    let dc_field = concat!(
        "from dataclasses import dataclass, field\n",
        "@dataclass\nclass Base:\n    x: int\n    items: list[int] = field(default_factory=list)\n",
        "class Sub(Base):\n    pass\n",
        "const s: Sub = Sub(3)\nprint(s.x, len(s.items))\n",
    );
    assert_ok_run_no_ruff("iss89_90", dc_field, &["3 0"]);

    let open_src = concat!(
        "import tempfile, os\n",
        "const p: str = os.path.join(tempfile.gettempdir(), \"tython_iss88.txt\")\n",
        "with open(p, \"w\") as f:\n    f.write(\"hello\")\n",
        "with open(p, \"r\") as f:\n    print(f.read())\n",
        "os.remove(p)\n",
    );
    assert_ok_run_no_ruff("iss88", open_src, &["hello"]);

    let gen_self = concat!(
        "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "    def same(self) -> Box[T]:\n        return self\n",
        "print(Box(4).same().v)\n",
    );
    assert_ok_run("iss91", gen_self, &["4"]);

    let call_any = concat!(
        "from collections.abc import Callable\n",
        "def f(x: int) -> int:\n    return x + 1\n",
        "const g: Callable[..., int] = f\nprint(g(5))\n",
    );
    assert_ok_run("iss92", call_any, &["6"]);

    let lam = "const f = lambda x=1: x + 1\nprint(f(), f(4), (lambda y: y * 2)(3))\n";
    assert_ok_run_no_ruff("iss93", lam, &["2 5 6"]);
}
