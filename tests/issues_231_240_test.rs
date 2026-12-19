//! Exact reproduction tests for GitHub issues `#231`–`#240`.

use std::fs;
use std::path::PathBuf;
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter().filter(|d| d.severity == Severity::Error).map(|d| d.code.to_string()).collect()
}

fn temp_dir(tag: &str) -> PathBuf
{
    let d = std::env::temp_dir().join(format!("tython_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn issue_231_threading_mro()
{
    let c1 = "import threading\nclass T(threading.Thread):\n    pass\nclass V(threading.Thread, T):\n    pass\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "import threading\nclass V(object, threading.Thread):\n    pass\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_232_float_unbound_and_len_key_map()
{
    let c1 = "const xs: list[int | float] = [1, 2.0]\nprint(list(map(float.is_integer, xs)))\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "const xs: list[int | float] = [1, 2.0]\nprint(sorted(xs, key=float.hex))\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "const xs: list[float] = [1.5]\nprint(sorted(xs, key=len))\n";
    assert!(err_codes(c3).contains(&"TY204".to_string()), "c3: {:?}", err_codes(c3));

    let c4 = "const xs: list[int] = [1]\nprint(list(map(len, xs)))\n";
    assert!(err_codes(c4).contains(&"TY204".to_string()), "c4: {:?}", err_codes(c4));
}

#[test]
fn issue_233_async_for_and_iterable_class()
{
    let c1 = "class Cnt:\n    def __iter__(self) -> Cnt:\n        return self\n    def __next__(self) -> int:\n        raise StopIteration\nasync def main() -> None:\n    async for x in Cnt():\n        print(x)\nimport asyncio\nasyncio.run(main())\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "from collections.abc import Iterable\nclass It:\n    n: int\n    def __init__(self) -> None:\n        self.n = 0\n    def __iter__(self) -> It:\n        return self\n    def __next__(self) -> str:\n        self.n += 1\n        if self.n > 2:\n            raise StopIteration\n        return \"a\"\ndef total(xs: Iterable[str]) -> int:\n    return len(list(xs))\nprint(total(It()))\nprint(\",\".join(It()))\n";
    assert!(err_codes(c2).is_empty(), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_234_call_order_local_cb_dunder_nested()
{
    let c1 = "class A:\n    def m(self) -> int:\n        return W()\ndef run() -> int:\n    let a: A = A()\n    return a.m()\nprint(run())\ndef W() -> int:\n    return 2\n";
    assert!(err_codes(c1).contains(&"TY202".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "from typing import Callable\ndef m() -> int:\n    return W()\ndef run(c: Callable[[], int]) -> int:\n    return c()\nprint(run(m))\ndef W() -> int:\n    return 2\n";
    assert!(err_codes(c2).contains(&"TY202".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "class A:\n    def __eq__(self, o: object) -> bool:\n        return W() == 2\nprint(A() == A())\ndef W() -> int:\n    return 2\n";
    assert!(err_codes(c3).contains(&"TY202".to_string()), "c3: {:?}", err_codes(c3));

    let c4 = "def make() -> int:\n    class A:\n        x: int = 1\n        def m(self) -> int:\n            return later()\n    return A().m()\nprint(make())\ndef later() -> int:\n    return 3\n";
    assert!(err_codes(c4).contains(&"TY202".to_string()), "c4: {:?}", err_codes(c4));

    let c5 = "class A:\n    def m(self) -> int:\n        return W()\ndef run() -> int:\n    let total: int = 0\n    for a in [A()]:\n        total += a.m()\n    return total\nprint(run())\ndef W() -> int:\n    return 2\n";
    assert!(err_codes(c5).contains(&"TY202".to_string()), "c5: {:?}", err_codes(c5));

    let c6 = "class A:\n    def __str__(self) -> str:\n        return str(W())\nprint(str(A()))\ndef W() -> int:\n    return 2\n";
    assert!(err_codes(c6).contains(&"TY202".to_string()), "c6: {:?}", err_codes(c6));
}

#[test]
fn issue_235_ordering_all_five_cases()
{
    let c1 = "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef outer[U](ys: list[U]) -> list[U]:\n    return srt(ys)\nclass N:\n    pass\nprint(outer([N(), N()]))\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "const ys: list[object] = [1, \"a\"]\nprint(sorted(ys))\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "class A:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __lt__(self, o: int) -> bool:\n        return self.v < o\nconst xs = [A(1), A(2)]\nprint(max(xs).v)\nxs.sort()\n";
    assert!(err_codes(c3).contains(&"TY204".to_string()), "c3: {:?}", err_codes(c3));

    let c4 = "from dataclasses import dataclass\n@dataclass(order=True)\nclass V[T]:\n    a: T\nprint(sorted([V(2), V(\"a\")]))\n";
    assert!(err_codes(c4).contains(&"TY204".to_string()), "c4: {:?}", err_codes(c4));

    let c5 = "from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int\n@dataclass(order=True)\nclass B:\n    a: A\nprint(B(A(1)) < B(A(2)))\nprint(sorted([B(A(2)), B(A(1))]))\n";
    assert!(err_codes(c5).is_empty(), "c5: {:?}", err_codes(c5));
}

#[test]
fn issue_236_dunder_arity_and_if_len()
{
    let c1 = "class A:\n    def __add__(self, o: A, extra: int) -> A:\n        return o\nprint(A() + A())\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "class B:\n    def __getitem__(self, i: int, j: int) -> int:\n        return i\nconst b = B()\nprint(b[1])\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "class C:\n    def __len__(self) -> float:\n        return 1.5\nif C():\n    print(\"x\")\n";
    assert!(err_codes(c3).contains(&"TY204".to_string()), "c3: {:?}", err_codes(c3));
}

#[test]
fn issue_237_init_reads_via_property_and_builtins()
{
    let c1 = "class A:\n    v: int\n    def __init__(self) -> None:\n        print(self.p)\n        self.v = 1\n    @property\n    def p(self) -> int:\n        return self.v\nprint(A().v)\n";
    assert!(err_codes(c1).contains(&"TY204".to_string()), "c1: {:?}", err_codes(c1));

    let c2 = "class B:\n    v: int\n    def __init__(self) -> None:\n        self.v = 1\n    @property\n    def p(self) -> int:\n        return self.v\nclass C(B):\n    w: int\n    def __init__(self) -> None:\n        self.w = self.p\n        super().__init__()\nprint(C().w)\n";
    assert!(err_codes(c2).contains(&"TY204".to_string()), "c2: {:?}", err_codes(c2));

    let c3 = "class A:\n    v: int\n    def __init__(self) -> None:\n        print(len(self))\n        self.v = 1\n    def __len__(self) -> int:\n        return self.v\nA()\n";
    assert!(err_codes(c3).contains(&"TY204".to_string()), "c3: {:?}", err_codes(c3));

    let c4 = "class A:\n    v: int\n    def __init__(self) -> None:\n        print(str(self))\n        self.v = 1\n    def __str__(self) -> str:\n        return str(self.v)\nA()\n";
    assert!(err_codes(c4).contains(&"TY204".to_string()), "c4: {:?}", err_codes(c4));
}

#[test]
fn issue_238_try_import_and_if_class_annotation()
{
    let c1 = "try:\n    import tomllib as T\nexcept ImportError:\n    import json as T\nprint(T.loads(\"a=1\"))\n";
    assert!(err_codes(c1).is_empty(), "c1: {:?}", err_codes(c1));

    let c2 = "import sys\nif len(sys.argv) > 5:\n    class K:\n        v: int = 1\nelse:\n    class K:\n        v: int = 2\ndef g(k: K) -> int:\n    return k.v\nprint(g(K()))\n";
    assert!(err_codes(c2).is_empty(), "c2: {:?}", err_codes(c2));
}

#[test]
fn issue_239_generic_staticmethod_bare_class()
{
    let src = "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n    @staticmethod\n    def sm(x: T) -> T:\n        return x\nprint(Box.sm(3))\n";
    assert!(err_codes(src).is_empty(), "239: {:?}", err_codes(src));
}

#[test]
fn issue_240_dotted_mid_init_and_json_decoder()
{
    let root = temp_dir("i240");
    fs::create_dir_all(root.join("pk").join("sub")).unwrap();
    fs::write(root.join("pk/__init__.typy"), "def top() -> int:\n    return 1\nV: int = 5\n").unwrap();
    fs::write(root.join("pk/sub/__init__.typy"), "def helper() -> int:\n    return 2\n").unwrap();
    fs::write(root.join("pk/sub/mod.typy"), "def g() -> int:\n    return 3\n").unwrap();
    let src = "import pk.sub.mod\nprint(pk.top(), pk.V, pk.sub.helper(), pk.sub.mod.g())\n";
    let main_p = root.join("c1.typy");
    fs::write(&main_p, src).unwrap();
    let mut loader = ModuleLoader::new(&[root.clone()]);
    let res = check_source_with_loader(src, &main_p.to_string_lossy(), &mut loader);
    let errs: Vec<_> = res.diagnostics.iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errs.is_empty(), "c1: {errs:?}");
    let _ = fs::remove_dir_all(&root);

    let c2 = "import collections.abc\nimport os.path as p\nimport json.decoder\nprint(json.decoder.JSONDecodeError)\n";
    assert!(err_codes(c2).is_empty(), "c2: {:?}", err_codes(c2));
}