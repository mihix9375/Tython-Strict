//! Reproduction regression tests for GitHub issues #188–#198.

mod common;

use common::{assert_ok_run_no_ruff, codes};

#[test]
fn test_issues_188_189_190_191()
{
    let s188_p = "class A:\n    @property\n    def p(self) -> int:\n        return W()\nlet a: A = A()\nprint(a.p)\ndef W() -> int:\n    return 2\n";
    assert!(codes(s188_p).contains(&"TY202".to_string()));
    let s188_len = "class A:\n    def __len__(self) -> int:\n        return W()\nprint(len(A()))\ndef W() -> int:\n    return 2\n";
    assert!(codes(s188_len).contains(&"TY202".to_string()));
    let s188_add = "class A:\n    def __add__(self, o: int) -> int:\n        return W() + o\nprint(A() + 1)\ndef W() -> int:\n    return 2\n";
    assert!(codes(s188_add).contains(&"TY202".to_string()));
    let s188_gi = "class A:\n    def __getitem__(self, i: int) -> int:\n        return W() + i\nprint(A()[0])\ndef W() -> int:\n    return 2\n";
    assert!(codes(s188_gi).contains(&"TY202".to_string()));

    let s189_fn = "class K:\n    x: int = helper()\ndef helper() -> int:\n    return 2\nprint(K.x)\n";
    assert!(codes(s189_fn).contains(&"TY202".to_string()));
    let s189_const = "class K:\n    x: int = LATER\nconst LATER: int = 2\nprint(K.x)\n";
    assert!(codes(s189_const).contains(&"TY202".to_string()));

    let s190_for = "def f() -> int:\n    let x: int = 0\n    for i in range(2):\n        del x\n    return 1\nprint(f())\n";
    assert!(codes(s190_for).contains(&"TY202".to_string()));
    let s190_while = "def f() -> int:\n    let x: int = 0\n    let n: int = 0\n    while n < 2:\n        n += 1\n        del x\n    return 1\nprint(f())\n";
    assert!(codes(s190_while).contains(&"TY202".to_string()));

    let s191 = concat!(
        "def f(c: bool) -> int:\n    let x: int = 0\n    let n: int = 0\n",
        "    while n < 3:\n        n += 1\n        if n == 1:\n            del x\n            continue\n",
        "        print(x)\n    return 1\nprint(f(True))\n",
    );
    assert!(codes(s191).contains(&"TY202".to_string()));
}

#[test]
fn test_issues_192_193_194()
{
    let s192_ind = concat!(
        "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n",
        "    def g() -> None:\n        nonlocal x\n        x = None\n",
        "    def h() -> None:\n        g()\n    h()\n    return x + 1\nprint(f(1))\n",
    );
    assert!(codes(s192_ind).contains(&"TY206".to_string()));
    let s192_loop = concat!(
        "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n",
        "    def g() -> None:\n        nonlocal x\n        x = None\n",
        "    for i in range(1):\n        g()\n    return x + 1\nprint(f(1))\n",
    );
    assert!(codes(s192_loop).contains(&"TY206".to_string()));
    let s192_alias = concat!(
        "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n",
        "    def g() -> None:\n        nonlocal x\n        x = None\n",
        "    let h = g\n    h()\n    return x + 1\nprint(f(1))\n",
    );
    assert!(codes(s192_alias).contains(&"TY206".to_string()));

    let s193 = concat!(
        "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\n",
        "def outer() -> int:\n    if gx is None:\n        return 0\n",
        "    clear()\n    return gx + 1\nprint(outer())\n",
    );
    assert!(codes(s193).contains(&"TY206".to_string()));

    let s194_bad = concat!(
        "class A:\n    v: int\n    def __init__(self, s: str) -> None:\n",
        "        try:\n            self.v = int(s)\n        except ValueError:\n            return\nprint(A(\"x\").v)\n",
    );
    assert!(codes(s194_bad).contains(&"TY204".to_string()));
    let s194_ok = concat!(
        "class A:\n    v: int\n    def __init__(self, s: str) -> None:\n",
        "        try:\n            self.v = int(s)\n        except ValueError:\n            return\n",
        "        finally:\n            self.v = 0\nprint(A(\"x\").v)\n",
    );
    assert_ok_run_no_ruff("iss194_ok", s194_ok, &["0"]);
}

#[test]
fn test_issues_195_196_197_198()
{
    let s195_m = "class A:\n    v: int\n    def __init__(self) -> None:\n        print(self.get())\n        self.v = 1\n    def get(self) -> int:\n        return self.v\nprint(A().v)\n";
    assert!(codes(s195_m).contains(&"TY204".to_string()));
    let s195_lam = "class A:\n    v: int\n    def __init__(self, n: int) -> None:\n        (lambda: self.v)()\n        self.v = n\nprint(A(1).v)\n";
    assert!(codes(s195_lam).contains(&"TY204".to_string()));
    let s195_in = "class A:\n    v: int\n    def __init__(self, c: bool) -> None:\n        def inner() -> int:\n            return self.v\n        print(inner())\n        self.v = 1\nprint(A(False).v)\n";
    assert!(codes(s195_in).contains(&"TY204".to_string()));

    let s196 = concat!(
        "class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\n    def get(self) -> int:\n        return self.v\n",
        "class C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.get()\n        super().__init__()\nprint(C().w)\n",
    );
    assert!(codes(s196).contains(&"TY204".to_string()));

    let s197_and = "def f(d: dict[str, int]) -> int:\n    if \"a\" in d and d.pop(\"a\") > 0:\n        return d[\"a\"]\n    return 0\nprint(f({\"a\": 1}))\n";
    assert!(codes(s197_and).contains(&"TY207".to_string()));
    let s197_ifexp = "let e: dict[str, int] = {\"a\": 1}\nif \"a\" in e:\n    let x: int = e.pop(\"a\", 0) if True else 0\n    print(e[\"a\"])\n";
    assert!(codes(s197_ifexp).contains(&"TY207".to_string()));

    let s198 = concat!(
        "import sys\ntry:\n    import tomllib as T\nexcept ImportError:\n    import json as T\n",
        "if len(sys.argv) > 5:\n    class K:\n        v: int = 1\nelse:\n    class K:\n        v: int = 2\n",
        "print(K.v, T is not None)\n",
    );
    assert_ok_run_no_ruff("iss198", s198, &["2 True"]);
}
