//! Regression tests for #291 (`@overload`), #295 (`Protocol`), and #296 (`Self`).

use crate::common::{assert_ok_run, codes, has_err};

#[test]
fn issue_291_overload_impl_compat_and_class_methods()
{
    let ok = concat!(
        "from typing import overload\n",
        "class Adder:\n",
        "    @overload\n    def add(self, x: int) -> int: ...\n",
        "    @overload\n    def add(self, x: str) -> str: ...\n",
        "    def add(self, x: int | str) -> int | str:\n        return x\n",
        "print(Adder().add(1) + 1, Adder().add('a') + 'b')\n",
    );
    assert_ok_run("i291_cls_ov", ok, &["2 ab"]);

    let bad_impl = concat!(
        "from typing import overload\n",
        "@overload\ndef f(x: int) -> int: ...\n",
        "@overload\ndef f(x: str) -> str: ...\n",
        "def f(x: int) -> int:\n    return x\n",
    );
    assert!(has_err(bad_impl, "TY204"), "{:?}", codes(bad_impl));
}

#[test]
fn issue_295_protocol_ellipsis_attrs_generic_and_docstring_abc()
{
    let ok = concat!(
        "from typing import Protocol\n",
        "class G(Protocol):\n    def greet(self) -> str: ...\n",
        "class N:\n    def greet(self) -> str:\n        return 'hi'\n",
        "def h(x: G) -> str:\n    return x.greet()\n",
        "print(h(N()))\n",
    );
    assert_ok_run("i295_proto", ok, &["hi"]);

    let attr_proto = concat!(
        "from typing import Protocol\n",
        "class HasName(Protocol):\n    name: str\n",
        "class User:\n    public name: str\n",
        "    def __init__(self, n: str) -> None:\n        self.name = n\n",
        "def show(x: HasName) -> str:\n    return x.name\n",
        "print(show(User('a')))\n",
    );
    assert_ok_run("i295_attr_proto", attr_proto, &["a"]);

    let doc_abc = concat!(
        "from abc import ABC, abstractmethod\n",
        "class A(ABC):\n    @abstractmethod\n    def f(self) -> int:\n        \"\"\"doc\"\"\"\n",
        "class B(A):\n    def f(self) -> int:\n        return 3\n",
        "print(B().f())\n",
    );
    assert_ok_run("i295_doc_abc", doc_abc, &["3"]);
}

#[test]
fn issue_296_self_return_chaining_in_subclass()
{
    let ok = concat!(
        "from typing import Self\n",
        "class B:\n    def me(self) -> Self:\n        return self\n",
        "    @classmethod\n    def make(cls) -> Self:\n        return cls()\n",
        "class C(B):\n    def g(self) -> int:\n        return 7\n",
        "print(C().me().g(), C.make().g())\n",
    );
    assert_ok_run("i296_self", ok, &["7 7"]);
}
