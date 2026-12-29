//! `__init__` definite assignment, declaration/call order, MRO, hashability, and interface mutability tests.

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes};

#[test]
fn test_issue_135_142_143_145_147_148()
{
    assert!(codes("class C:\n    def m(self) -> int:\n        return K\nprint(C().m())\nconst K: int = 5\n").contains(&"TY202".to_string()));
    assert!(codes("def f() -> list[int]:\n    return [K for _ in range(1)]\nprint(f())\nconst K: int = 5\n").contains(&"TY202".to_string()));
    assert!(codes("def f() -> int:\n    assert K > 0\n    return 1\nprint(f())\nconst K: int = 5\n").contains(&"TY202".to_string()));
    assert!(codes("def f() -> int:\n    def g() -> int:\n        return K\n    return g()\nprint(f())\nconst K: int = 5\n").contains(&"TY202".to_string()));
    assert!(codes("def d(fn: unknown) -> int:\n    return 1\nclass K:\n    @d\n    def m(self) -> str:\n        return \"a\"\nconst k: K = K()\nconst s: str = k.m()\nprint(s)\n").contains(&"TY204".to_string()));
    assert_ok_run("iss143", "class A:\n    public x: int\n    def __init__(self) -> None:\n        self.x = 1\nclass B(A):\n    public x: int\n    def __init__(self) -> None:\n        super().__init__()\nprint(B().x)\n", &["1"]);
    assert!(codes("class K:\n    def m(self) -> int:\n        return helper()\nprint(K().m())\ndef helper() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class C:\n    x: int\n    y: int\n    def __init__(self, n: int) -> None:\n        self.x = 1\n        while n > 0:\n            if n == 3:\n                return\n            n -= 1\n        self.y = 2\n").contains(&"TY204".to_string()));
    assert!(codes("class C:\n    x: int\n    y: int\n    def __init__(self, xs: list[int]) -> None:\n        self.x = 1\n        for n in xs:\n            if n == 3:\n                return\n        self.y = 2\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    def f(self) -> int:\n        return 1\nclass B(A):\n    def m(self) -> int:\n        return (lambda: super().f())()\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_153_154_155_157_159_162_163_168_169()
{
    assert!(codes("class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        for i in [1]:\n            print(self.v)\n        self.v = 1\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        while c:\n            print(self.v)\n        self.v = 1\n").contains(&"TY204".to_string()));
    assert!(codes("class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.v + 1\n        super().__init__()\n").contains(&"TY204".to_string()));
    assert_ok_run("iss154_ok", "class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        super().__init__()\n        self.w = self.v + 1\nprint(C().w)\n", &["2"]);
    assert_ok_run("iss155_tup", "class A:\n    v: int\n    w: int\n    def __init__(self) -> None:\n        self.v, self.w = 1, 2\nprint(A().v, A().w)\n", &["1 2"]);
    assert_ok_run("iss155_ch", "class A:\n    a: int\n    b: int\n    def __init__(self) -> None:\n        self.a = self.b = 0\nprint(A().a, A().b)\n", &["0 0"]);
    assert_ok_run_no_ruff("iss157_f", "class A:\n    v: int\n    def __init__(self, xs: list[int]) -> None:\n        for x in xs:\n            self.v = x\n        else:\n            self.v = 9\nprint(A([]).v)\n", &["9"]);
    assert_ok_run("iss157_w", "class A:\n    v: int\n    def __init__(self) -> None:\n        while True:\n            self.v = 1\n            break\nprint(A().v)\n", &["1"]);
    assert_ok_run("iss159_fn", "import sys\ndef f() -> int:\n    return K\nif len(sys.argv) > 5:\n    const K: int = 1\nelse:\n    const K: int = 2\nprint(f())\n", &["2"]);
    assert_ok_run("iss159_mod", "import sys\nif len(sys.argv) > 5:\n    const K: int = 1\nelse:\n    const K: int = 2\nprint(K)\n", &["2"]);
    assert_ok_run("iss162", "def f() -> None:\n    return None\nprint(f())\n", &["None"]);
    assert!(codes("def f() -> None:\n    return 1\n").contains(&"TY204".to_string()));
    assert_ok_run("iss163", "def main() -> None:\n    print(\"hi\")\nif __name__ == \"__main__\":\n    main()\n", &["hi"]);
    assert!(codes("class A:\n    pass\nclass B(A):\n    pass\nclass E(A, B):\n    pass\n").contains(&"TY204".to_string()));
    assert!(codes("class Node[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\nclass Sub(Node[Sub]):\n    pass\n").contains(&"TY202".to_string()));
}

#[test]
fn test_issue_187_188_189_194_195_196_202()
{
    assert!(codes("class A:\n    def m(self) -> int:\n        return W()\ndef run(a: A) -> int:\n    return a.m()\nprint(run(A()))\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def m(self) -> int:\n        return W()\nclass B(A):\n    def n(self) -> int:\n        return self.m()\nlet b: B = B()\nprint(b.n())\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def m(self) -> int:\n        return W()\nclass B(A):\n    def m(self) -> int:\n        return super().m() + 1\nprint(B().m())\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    @property\n    def p(self) -> int:\n        return W()\nlet a: A = A()\nprint(a.p)\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def __len__(self) -> int:\n        return W()\nprint(len(A()))\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def __add__(self, o: int) -> int:\n        return W() + o\nprint(A() + 1)\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    def __getitem__(self, i: int) -> int:\n        return W() + i\nprint(A()[0])\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(codes("class K:\n    x: int = helper()\ndef helper() -> int:\n    return 2\nprint(K.x)\n").contains(&"TY202".to_string()));
    assert!(codes("class K:\n    x: int = LATER\nconst LATER: int = 2\nprint(K.x)\n").contains(&"TY202".to_string()));
    assert!(codes("class A:\n    v: int\n    def __init__(self, s: str) -> None:\n        try:\n            self.v = int(s)\n        except ValueError:\n            return\nprint(A(\"x\").v)\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss194_ok", "class A:\n    v: int\n    def __init__(self, s: str) -> None:\n        try:\n            self.v = int(s)\n        except ValueError:\n            return\n        finally:\n            self.v = 0\nprint(A(\"x\").v)\n", &["0"]);
    assert!(codes("class A:\n    v: int\n    def __init__(self) -> None:\n        print(self.get())\n        self.v = 1\n    def get(self) -> int:\n        return self.v\nprint(A().v)\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    v: int\n    def __init__(self, n: int) -> None:\n        (lambda: self.v)()\n        self.v = n\nprint(A(1).v)\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        def inner() -> int:\n            return self.v\n        print(inner())\n        self.v = 1\nprint(A(False).v)\n").contains(&"TY204".to_string()));
    assert!(codes("class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\n    def get(self) -> int:\n        return self.v\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.get()\n        super().__init__()\nprint(C().w)\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    pass\nclass B(A):\n    pass\nclass K(object, B):\n    pass\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss202_ok", "class A:\n    pass\nclass B(A):\n    pass\nclass K(B, object):\n    pass\nprint(type(K()).__name__)\n", &["K"]);
}

#[test]
fn test_issue_231_234_237_238_243_248_and_interface_mutability()
{
    assert!(err_codes("import threading\nclass T(threading.Thread):\n    pass\nclass V(threading.Thread, T):\n    pass\n").contains(&"TY204".to_string()));
    assert!(err_codes("import threading\nclass V(object, threading.Thread):\n    pass\n").contains(&"TY204".to_string()));
    assert!(err_codes("class A:\n    def m(self) -> int:\n        return W()\ndef run() -> int:\n    let a: A = A()\n    return a.m()\nprint(run())\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(err_codes("from typing import Callable\ndef m() -> int:\n    return W()\ndef run(c: Callable[[], int]) -> int:\n    return c()\nprint(run(m))\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(err_codes("class A:\n    def __eq__(self, o: object) -> bool:\n        return W() == 2\nprint(A() == A())\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(err_codes("def make() -> int:\n    class A:\n        x: int = 1\n        def m(self) -> int:\n            return later()\n    return A().m()\nprint(make())\ndef later() -> int:\n    return 3\n").contains(&"TY202".to_string()));
    assert!(err_codes("class A:\n    def m(self) -> int:\n        return W()\ndef run() -> int:\n    let total: int = 0\n    for a in [A()]:\n        total += a.m()\n    return total\nprint(run())\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(err_codes("class A:\n    def __str__(self) -> str:\n        return str(W())\nprint(str(A()))\ndef W() -> int:\n    return 2\n").contains(&"TY202".to_string()));
    assert!(err_codes("class A:\n    v: int\n    def __init__(self) -> None:\n        print(self.p)\n        self.v = 1\n    @property\n    def p(self) -> int:\n        return self.v\nprint(A().v)\n").contains(&"TY204".to_string()));
    assert!(err_codes("class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\n    @property\n    def p(self) -> int:\n        return self.v\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.p\n        super().__init__()\nprint(C().w)\n").contains(&"TY204".to_string()));
    assert!(err_codes("class A:\n    v: int\n    def __init__(self) -> None:\n        print(len(self))\n        self.v = 1\n    def __len__(self) -> int:\n        return self.v\nA()\n").contains(&"TY204".to_string()));
    assert!(err_codes("class A:\n    v: int\n    def __init__(self) -> None:\n        print(str(self))\n        self.v = 1\n    def __str__(self) -> str:\n        return str(self.v)\nA()\n").contains(&"TY204".to_string()));
    assert!(err_codes("import sys\nif len(sys.argv) > 5:\n    class K:\n        v: int = 1\nelse:\n    class K:\n        v: int = 2\ndef g(k: K) -> int:\n    return k.v\nprint(g(K()))\n").is_empty());
    assert!(err_codes("from dataclasses import dataclass\n@dataclass\nclass E:\n    x: int\nclass P(E):\n    pass\nprint({P(1): 1})\n").contains(&"TY204".to_string()));
    assert!(err_codes("class Eq:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __eq__(self, o: object) -> bool:\n        return isinstance(o, Eq) and o.v == self.v\nconst d: dict[Eq, int] = {Eq(1): 2}\nprint(d)\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass\n@dataclass(frozen=True)\nclass F:\n    xs: list[int]\nd: dict[F, int] = {F([1]): 1}\nprint(d)\n").contains(&"TY204".to_string()));
    assert!(err_codes("class A:\n    x: int = 5\n    y: int = x + 1\nprint(A.y)\n").is_empty());
}

#[test]
fn interface_mutability_and_match_object_pattern()
{
    assert!(err_codes("interface HasX:\n    x: int\nclass ReadOnlyX:\n    @property\n    def x(self) -> int:\n        return 1\ndef m(h: HasX) -> None:\n    h.x = 2\nm(ReadOnlyX())\n").contains(&"TY204".to_string()));
    assert!(err_codes("class Base:\n    x: int\n    def __init__(self) -> None:\n        self.x = 0\nclass Sub(Base):\n    @property\n    def x(self) -> int:\n        return 1\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass\ninterface HasX:\n    x: int\n@dataclass(frozen=True)\nclass FrozenX:\n    x: int\ndef m(h: HasX) -> None:\n    h.x = 2\nm(FrozenX(1))\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("audit_iface_rw", "interface HasX:\n    x: int\nclass ReadWriteX:\n    private _x: int\n    def __init__(self, x: int) -> None:\n        self._x = x\n    @property\n    def x(self) -> int:\n        return self._x\n    @x.setter\n    def x(self, v: int) -> None:\n        self._x = v\ndef m(h: HasX) -> int:\n    h.x = 5\n    return h.x\nprint(m(ReadWriteX(1)))\n", &["5"]);
    assert_ok_run_no_ruff("audit_match_obj", "def f(x: int | str) -> int:\n    match x:\n        case int():\n            return 1\n        case object():\n            return 2\nprint(f(1), f(\"a\"))\n", &["1 2"]);
    assert!(err_codes("def f(x: int | str) -> int:\n    match x:\n        case object(y):\n            return 1\n    return 0\n").contains(&"TY204".to_string()));
    assert!(err_codes("def f(x: int | str) -> int:\n    match x:\n        case object(x=v):\n            return 1\n").contains(&"TY210".to_string()));
}
