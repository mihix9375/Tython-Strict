//! Regression tests for #284 (ellipsis bodies & `@overload`) and #285 (PEP 695/696 bounds, defaults, `**P`).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, build_and_ruff, codes, has_err};

#[test]
fn issue_284_ellipsis_bodies_abstractmethod_and_value()
{
    let src = concat!(
        "from abc import ABC, abstractmethod\n",
        "class Shape(ABC):\n    @abstractmethod\n    def area(self) -> int: ...\n",
        "class PassShape(ABC):\n    @abstractmethod\n    def area(self) -> int:\n        pass\n",
        "class Box(Shape):\n    def area(self) -> int:\n        return 4\n",
        "class AppError(Exception): ...\n",
        "def show(x: object) -> None:\n    print(x)\n",
        "print(Box().area(), AppError(\"x\"))\nshow(...)\n",
    );
    assert_ok_run("i284_abs", src, &["4 x", "Ellipsis"]);

    let bad_ret = "def f() -> int: ...\n";
    assert!(has_err(bad_ret, "TY208"), "{:?}", codes(bad_ret));
}

#[test]
fn issue_284_overloads_dispatch_missing_impl_and_pyi_clean()
{
    let src = concat!(
        "from typing import overload\n",
        "@overload\ndef twice(x: int) -> int: ...\n",
        "@overload\ndef twice(x: str) -> str: ...\n",
        "def twice(x: int | str) -> int | str:\n    return x * 2\n",
        "print(twice(2) + 1, twice(\"a\") + \"b\")\n",
    );
    assert_ok_run("i284_ov", src, &["5 aab"]);

    let (_tmp, _py, pyi_p) = build_and_ruff("i284_ov_pyi", src, "ov_mod");
    let pyi = std::fs::read_to_string(&pyi_p).expect("read pyi");
    assert!(pyi.matches("@overload").count() == 2, "pyi={pyi}");
    assert!(!pyi.contains("x: int | str"), "impl should be omitted in .pyi:\n{pyi}");

    let missing_impl = concat!(
        "from typing import overload\n",
        "@overload\ndef f(x: int) -> int: ...\n",
        "@overload\ndef f(x: str) -> str: ...\n",
    );
    assert!(!codes(missing_impl).is_empty(), "expected missing overload impl error");
}

#[test]
fn issue_285_type_param_bounds_constraints_defaults_and_paramspec()
{
    let bound_ok = concat!(
        "def bigger[T: float](a: T, b: T) -> T:\n    return a if a > b else b\n",
        "print(bigger(1.5, 2.5))\n",
    );
    assert_ok_run_no_ruff("i285_bound", bound_ok, &["2.5"]);
    assert!(has_err(&format!("{bound_ok}print(bigger(\"a\", \"b\"))\n"), "TY204"));

    let bound_ruff = concat!(
        "def pick[T: float](a: T, b: T) -> T:\n    if a > b:\n        print(\"gt\")\n    return a\n",
        "print(pick(2.5, 1.5))\n",
    );
    assert_ok_run("i285_bound_ruff", bound_ruff, &["gt", "2.5"]);

    let constr_ok = concat!(
        "def same[T: (int, str)](x: T) -> T:\n    return x\n",
        "print(same(\"a\"), same(1))\n",
    );
    assert_ok_run("i285_constr", constr_ok, &["a 1"]);
    assert!(has_err(&format!("{constr_ok}print(same(1.5))\n"), "TY204"));

    let default_tp = concat!(
        "class Box[T = int]:\n    public v: T\n",
        "    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "print(Box(7).v)\n",
    );
    assert_ok_run("i285_default", default_tp, &["7"]);

    let ps_ok = concat!(
        "from collections.abc import Callable\n",
        "def logged[**P, R](f: Callable[P, R]) -> Callable[P, R]:\n    return f\n",
        "@logged\ndef add(a: int, b: int) -> int:\n    return a + b\n",
        "def mul(a: int, b: int) -> int:\n    return a * b\n",
        "print(add(1, 2), logged(mul)(3, 4))\n",
    );
    assert_ok_run("i285_ps", ps_ok, &["3 12"]);

    let ps_bad = format!("{ps_ok}print(add(\"x\", 2))\n");
    assert!(has_err(&ps_bad, "TY204"), "{:?}", codes(&ps_bad));
}
