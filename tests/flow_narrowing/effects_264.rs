//! Regression tests for #264 (function-local class global/outer-let writes and peripherals).

use crate::common::{err_codes, has_err};

#[test]
fn issue_264_local_class_method_and_dunder_global_writes()
{
    let method_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def m(self) -> None:\n",
        "            g = None\n",
        "    const a = A()\n",
        "    if g is None:\n        return 0\n",
        "    a.m()\n",
        "    return g + 1\n",
    );
    assert!(has_err(method_repro, "TY206"), "{:?}", err_codes(method_repro));

    let init_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def __init__(self) -> None:\n",
        "            g = None\n",
        "    if g is None:\n        return 0\n",
        "    const a = A()\n",
        "    return g + 1\n",
    );
    assert!(has_err(init_repro, "TY206"), "{:?}", err_codes(init_repro));

    let post_init = concat!(
        "from dataclasses import dataclass\n",
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    @dataclass\n",
        "    class A:\n",
        "        x: int\n",
        "        def __post_init__(self) -> None:\n",
        "            g = None\n",
        "    if g is None:\n        return 0\n",
        "    const a = A(1)\n",
        "    return g + 1\n",
    );
    assert!(has_err(post_init, "TY206"), "{:?}", err_codes(post_init));

    let len_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def __len__(self) -> int:\n",
        "            g = None\n",
        "            return 0\n",
        "    const a = A()\n",
        "    if g is None:\n        return 0\n",
        "    const n = len(a)\n",
        "    return g + n\n",
    );
    assert!(has_err(len_repro, "TY206"), "{:?}", err_codes(len_repro));

    let add_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def __add__(self, o: int) -> int:\n",
        "            g = None\n",
        "            return o\n",
        "    const a = A()\n",
        "    if g is None:\n        return 0\n",
        "    const n = a + 1\n",
        "    return g + n\n",
    );
    assert!(has_err(add_repro, "TY206"), "{:?}", err_codes(add_repro));

    let with_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def __enter__(self) -> int:\n            return 1\n",
        "        def __exit__(self, *args: unknown) -> None:\n            g = None\n",
        "    const a = A()\n",
        "    if g is None:\n        return 0\n",
        "    with a:\n        pass\n",
        "    return g + 1\n",
    );
    assert!(has_err(with_repro, "TY206"), "{:?}", err_codes(with_repro));

    let prop_repro = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        @property\n",
        "        def p(self) -> int:\n",
        "            g = None\n",
        "            return 1\n",
        "    const a = A()\n",
        "    if g is None:\n        return 0\n",
        "    const n = a.p\n",
        "    return g + n\n",
    );
    assert!(has_err(prop_repro, "TY206"), "{:?}", err_codes(prop_repro));
}

#[test]
fn issue_264_peripherals_nested_helper_closure_caller_interface()
{
    let nested_helper = concat!(
        "let g: int | None = 1\n",
        "def f() -> int:\n",
        "    class A:\n",
        "        def m(self) -> None:\n            g = None\n",
        "    const a = A()\n",
        "    def helper() -> None:\n        a.m()\n",
        "    if g is None:\n        return 0\n",
        "    helper()\n",
        "    return g + 1\n",
    );
    assert!(has_err(nested_helper, "TY206"), "{:?}", err_codes(nested_helper));

    let dunder_closure = concat!(
        "def f() -> int:\n",
        "    let x: int | None = 1\n",
        "    def clear_x() -> None:\n        x = None\n",
        "    class A:\n",
        "        def __len__(self) -> int:\n",
        "            clear_x()\n",
        "            return 0\n",
        "    const a = A()\n",
        "    if x is None:\n        return 0\n",
        "    const n = len(a)\n",
        "    return x + n\n",
    );
    assert!(has_err(dunder_closure, "TY206"), "{:?}", err_codes(dunder_closure));

    let ext_caller = concat!(
        "let g: int | None = 1\n",
        "def f() -> None:\n",
        "    class A:\n",
        "        def m(self) -> None:\n            g = None\n",
        "    A().m()\n",
        "def main() -> int:\n",
        "    if g is None:\n        return 0\n",
        "    f()\n",
        "    return g + 1\n",
    );
    assert!(has_err(ext_caller, "TY206"), "{:?}", err_codes(ext_caller));

    let via_iface = concat!(
        "interface HasLen:\n    def __len__(self) -> int:\n        ...\n",
        "def f() -> int:\n",
        "    let x: int | None = 1\n",
        "    class A:\n",
        "        def __len__(self) -> int:\n",
        "            x = None\n",
        "            return 0\n",
        "    def use(h: HasLen) -> int:\n        return len(h)\n",
        "    if x is None:\n        return 0\n",
        "    const n = use(A())\n",
        "    return x + n\n",
    );
    assert!(has_err(via_iface, "TY206"), "{:?}", err_codes(via_iface));
}
