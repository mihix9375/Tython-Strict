//! Reproduction and regression tests for Issues #151 through #163.

mod common;

use common::{assert_ok_run, assert_ok_run_no_ruff, codes};

#[test]
fn test_issue_151_del_in_while_for_with()
{
    let w = "def f(c: bool) -> int:\n    let x: int = 0\n    while c:\n        del x\n        c = False\n    return x\n";
    assert!(codes(w).contains(&"TY202".to_string()));
    let fr = "def f(xs: list[int]) -> int:\n    let x: int = 0\n    for _ in xs:\n        del x\n    return x\n";
    assert!(codes(fr).contains(&"TY202".to_string()));
    let wi = "class CM:\n    def __enter__(self) -> int:\n        return 1\n    def __exit__(self, *a: unknown) -> None:\n        pass\ndef f() -> int:\n    let x: int = 0\n    with CM():\n        del x\n    return x\n";
    assert!(codes(wi).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_152_double_del_local()
{
    let src = "def f() -> int:\n    let x: int = 0\n    del x\n    del x\n    return 1\n";
    assert!(codes(src).contains(&"TY202".to_string()));
}

#[test]
fn test_issue_153_field_read_in_loop_in_init()
{
    let f = "class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        for i in [1]:\n            print(self.v)\n        self.v = 1\n";
    assert!(codes(f).contains(&"TY204".to_string()));
    let w = "class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        while c:\n            print(self.v)\n        self.v = 1\n";
    assert!(codes(w).contains(&"TY204".to_string()));
}

#[test]
fn test_issue_154_parent_field_read_before_super_init()
{
    let bad = "class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.v + 1\n        super().__init__()\n";
    assert!(codes(bad).contains(&"TY204".to_string()));
    let ok = "class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        super().__init__()\n        self.w = self.v + 1\nprint(C().w)\n";
    assert_ok_run("iss154_ok", ok, &["2"]);
}

#[test]
fn test_issue_155_tuple_and_chain_self_assign_in_init()
{
    let tup = "class A:\n    v: int\n    w: int\n    def __init__(self) -> None:\n        self.v, self.w = 1, 2\nprint(A().v, A().w)\n";
    assert_ok_run("iss155_tup", tup, &["1 2"]);
    let ch = "class A:\n    a: int\n    b: int\n    def __init__(self) -> None:\n        self.a = self.b = 0\nprint(A().a, A().b)\n";
    assert_ok_run("iss155_ch", ch, &["0 0"]);
}

#[test]
fn test_issue_156_while_true_break_and_for_else_narrowing()
{
    let w = "def f() -> int:\n    let x: int | None = None\n    while True:\n        x = 1\n        break\n    return x\nprint(f())\n";
    assert_ok_run("iss156_w", w, &["1"]);
    let fr = "def f(xs: list[int]) -> int:\n    let x: int | None = None\n    for v in xs:\n        x = v\n    else:\n        x = 9\n    return x\nprint(f([]))\n";
    assert_ok_run_no_ruff("iss156_f", fr, &["9"]);
}

#[test]
fn test_issue_157_for_else_and_while_true_break_init()
{
    let fr = "class A:\n    v: int\n    def __init__(self, xs: list[int]) -> None:\n        for x in xs:\n            self.v = x\n        else:\n            self.v = 9\nprint(A([]).v)\n";
    assert_ok_run_no_ruff("iss157_f", fr, &["9"]);
    let wt = "class A:\n    v: int\n    def __init__(self) -> None:\n        while True:\n            self.v = 1\n            break\nprint(A().v)\n";
    assert_ok_run("iss157_w", wt, &["1"]);
}

#[test]
fn test_issue_158_nonlocal_rebind_invalidates_narrowing()
{
    let src = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    def g() -> None:\n        nonlocal x\n        x = None\n    g()\n    return x + 1\n";
    assert!(codes(src).contains(&"TY206".to_string()));
}

#[test]
fn test_issue_159_const_in_both_if_else_branches()
{
    let fn_read = "import sys\ndef f() -> int:\n    return K\nif len(sys.argv) > 5:\n    const K: int = 1\nelse:\n    const K: int = 2\nprint(f())\n";
    assert_ok_run("iss159_fn", fn_read, &["2"]);
    let mod_read = "import sys\nif len(sys.argv) > 5:\n    const K: int = 1\nelse:\n    const K: int = 2\nprint(K)\n";
    assert_ok_run("iss159_mod", mod_read, &["2"]);
}

#[test]
fn test_issue_160_dataclass_field_init_false()
{
    let src = "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = 0\n    y: int = field(init=False)\n    def __post_init__(self) -> None:\n        self.y = self.x + 1\nprint(A(3))\n";
    assert_ok_run("iss160", src, &["A(x=3, y=4)"]);
}

#[test]
fn test_issue_161_user_dunders_add_len_getitem()
{
    let src = "class N:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __add__(self, o: N) -> N:\n        return N(self.v + o.v)\n    def __len__(self) -> int:\n        return self.v\n    def __getitem__(self, i: int) -> int:\n        return i\nprint((N(1) + N(2)).v, len(N(3)), N(2)[1])\n";
    assert_ok_run("iss161", src, &["3 3 1"]);
}

#[test]
fn test_issue_162_return_none_in_none_func()
{
    assert_ok_run("iss162", "def f() -> None:\n    return None\nprint(f())\n", &["None"]);
    assert!(codes("def f() -> None:\n    return 1\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_163_module_level_dunder_name()
{
    let src = "def main() -> None:\n    print(\"hi\")\nif __name__ == \"__main__\":\n    main()\n";
    assert_ok_run("iss163", src, &["hi"]);
}
