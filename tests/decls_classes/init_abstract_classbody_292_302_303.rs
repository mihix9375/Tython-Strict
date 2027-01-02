//! Regression tests for #292 (`self.x: T`), #302 (abstract classes), and #303 (class body).

use crate::common::{assert_ok_run, codes, has_err};

#[test]
fn issue_292_self_annotated_init_and_post_init()
{
    let missing = "class A:\n    def __init__(self, n: int) -> None:\n        if n > 0:\n            self.n: int = n\n";
    assert!(!codes(missing).is_empty(), "expected missing init error for self.n: int = n");

    let post_init = concat!(
        "from dataclasses import dataclass\n",
        "@dataclass\nclass A:\n    a: int\n",
        "    def __post_init__(self) -> None:\n        self.b: int = self.a * 2\n",
        "print(A(2).b)\n",
    );
    assert_ok_run("i292_post", post_init, &["4"]);

    let bad_method = "class A:\n    def set(self) -> None:\n        self.x: int = 1\n";
    assert!(has_err(bad_method, "TY204"), "{:?}", codes(bad_method));
}

#[test]
fn issue_302_abstract_super_dataclass_prop_and_type_var_ctor()
{
    let super_abs = concat!(
        "from abc import ABC, abstractmethod\n",
        "class A(ABC):\n    @abstractmethod\n    def f(self) -> int: ...\n",
        "class B(A):\n    def f(self) -> int:\n        return super().f()\n",
    );
    assert!(has_err(super_abs, "TY204"), "{:?}", codes(super_abs));

    let dc_prop = concat!(
        "from abc import ABC, abstractmethod\nfrom dataclasses import dataclass\n",
        "class A(ABC):\n    @property\n    @abstractmethod\n    def n(self) -> int: ...\n",
        "@dataclass\nclass B(A):\n    n: int\n",
        "print(B(1).n)\n",
    );
    assert!(has_err(dc_prop, "TY204"), "{:?}", codes(dc_prop));

    let type_ctor = concat!(
        "from abc import ABC, abstractmethod\n",
        "class A(ABC):\n    @abstractmethod\n    def f(self) -> int: ...\n",
        "class B(A):\n    def f(self) -> int:\n        return 1\n",
        "def mk(c: type[A]) -> int:\n    return c().f()\n",
        "print(mk(B))\n",
    );
    assert_ok_run("i302_ctor", type_ctor, &["1"]);
}

#[test]
fn issue_303_class_kwargs_nested_order_const_and_init_subclass()
{
    let bad_kw_val = "class B:\n    def __init_subclass__(cls, n: int) -> None:\n        print(n + 1)\nclass A(B, n=nothing):\n    pass\n";
    assert!(has_err(bad_kw_val, "TY202"), "{:?}", codes(bad_kw_val));

    let bad_kw_name = "class A(zzz=1):\n    pass\n";
    assert!(has_err(bad_kw_name, "TY204"), "{:?}", codes(bad_kw_name));

    let bad_meta = "class A(metaclass=1):\n    pass\n";
    assert!(has_err(bad_meta, "TY204"), "{:?}", codes(bad_meta));

    let nested_ok = concat!(
        "from dataclasses import dataclass\n",
        "class A:\n    class Kind:\n        pass\n    def make(self) -> \"A.Kind\":\n        return A.Kind()\n",
        "class C(A.Kind):\n    pass\n",
        "class O:\n    @dataclass\n    class P:\n        a: int = 0\n",
        "print(O.P(1).a, isinstance(C(), A.Kind))\n",
    );
    assert_ok_run("i303_nested", nested_ok, &["1 True"]);

    let order_ok = concat!(
        "from collections.abc import Callable\n",
        "def d(f: Callable[[], None]) -> Callable[[], None]:\n    print('method')\n    return f\n",
        "class A:\n    @staticmethod\n    @d\n    def m() -> None:\n        pass\n",
        "    class I:\n        print('nested')\n",
    );
    assert_ok_run("i303_order", order_ok, &["method", "nested"]);

    let const_k = "class A:\n    const K = 1\nprint(A.K + 1)\n";
    assert_ok_run("i303_const", const_k, &["2"]);

    let bad_is = "class B:\n    def show(self) -> None:\n        print('x')\n    def __init_subclass__(cls) -> None:\n        cls.show()\n";
    assert!(has_err(bad_is, "TY204"), "{:?}", codes(bad_is));
}
