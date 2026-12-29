//! Ordering, dunder arity, callable instances, unbound methods, `open()` mode, and `#253`/`#260` regressions.

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes, err_msgs};

#[test]
fn test_issue_180_182_183_186_ordering_key_and_len()
{
    assert!(codes("def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nclass N:\n    pass\nprint(srt([N(), N()]))\n").contains(&"TY204".to_string()));
    assert!(codes("def m[T](a: T, b: T) -> T:\n    return max(a, b)\nclass N:\n    pass\nprint(m(N(), N()))\n").contains(&"TY204".to_string()));
    assert!(codes("def srt[T](xs: list[T]) -> None:\n    xs.sort()\nclass N:\n    pass\nsrt([N(), N()])\n").contains(&"TY204".to_string()));
    assert_ok_run("iss180_ok", "def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef m[T](a: T, b: T) -> T:\n    return max(a, b)\nprint(srt([3, 1, 2])[0], m(1, 2))\n", &["1 2"]);
    assert!(codes("class Key:\n    def __call__(self, s: str, extra: int) -> int:\n        return len(s)\nprint(sorted([\"a\", \"bb\"], key=Key()))\n").contains(&"TY204".to_string()));
    assert!(codes("def k(s: str, extra: int) -> int:\n    return len(s)\nprint(sorted([\"a\", \"bb\"], key=k))\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss182_ok", "class Key:\n    def __call__(self, s: str) -> int:\n        return len(s)\nprint(sorted([\"bb\", \"a\"], key=Key())[0])\n", &["a"]);
    assert!(codes("class B:\n    def __len__(self) -> str:\n        return \"3\"\nprint(len(B()))\n").contains(&"TY204".to_string()));
    assert!(codes("class B:\n    def __len__(self, extra: int) -> int:\n        return extra\nprint(len(B()))\n").contains(&"TY204".to_string()));
    assert!(codes("const xs: list[int] = [1, 2]\nprint(sorted(xs, key=str.lower))\n").contains(&"TY204".to_string()));
    assert!(codes("def k(s: str) -> int:\n    return len(s)\nconst xs: list[int] = [1, 2]\nprint(sorted(xs, key=k))\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_199_200_207_210_216_245_246()
{
    let s199 = "class N:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __iadd__(self, o: int) -> N:\n        return N(self.v + o)\nclass A:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __add__(self, o: A) -> A:\n        return A(self.v + o.v)\n    def __radd__(self, o: int) -> A:\n        return A(self.v + o)\n    def __abs__(self) -> int:\n        return abs(self.v)\nlet n: N = N(3)\nn += 5\nprint(n.v, sum([A(1), A(2)]).v, abs(A(-4)))\n";
    assert_ok_run_no_ruff("iss199", s199, &["8 3 4"]);
    assert_ok_run_no_ruff("iss200", "const ys: list[int] = [1, 2, 8]\nconst fs: list[float] = [1.0, 2.5]\nprint(list(map(int.bit_length, ys)), list(map(float.is_integer, fs)), list(map(int.__abs__, [-1])))\n", &["[1, 2, 4] [True, False] [1]"]);
    assert!(codes("def rd(mode: str) -> None:\n    with open(\"o.bin\", mode) as f:\n        const s: str = f.read()\n        print(s.upper())\n").contains(&"TY204".to_string()));
    assert!(codes("const mode = \"rb\"\nwith open(\"o.bin\", mode) as f:\n    const s: str = f.read()\n    print(s.upper())\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss207_ok", "const mode = \"r\"\ndef rd() -> str:\n    with open(\"o.txt\", mode) as f:\n        const s: str = f.read()\n        return s\nprint(callable(rd))\n", &["True"]);
    assert_ok_run_no_ruff("iss210", "class It:\n    i: int\n    def __init__(self) -> None:\n        self.i = 0\n    def __iter__(self) -> It:\n        return self\n    def __next__(self) -> int:\n        self.i += 1\n        if self.i > 3:\n            raise StopIteration\n        return self.i\nconst it = It()\nfor x in it:\n    print(x)\n", &["1", "2", "3"]);
    assert!(codes("class C:\n    def __contains__(self, x: int) -> bool:\n        return x > 0\nprint(\"a\" in C())\n").contains(&"TY204".to_string()));
    assert_ok_run("iss216_ok", "class C:\n    def __contains__(self, x: int) -> bool:\n        return x > 0\nprint(1 in C(), 1 not in C())\n", &["True False"]);
    assert!(err_codes("from typing import Callable\ndef f(g: Callable[[int], int]) -> int:\n    return g(2)\nclass C:\n    def __call__(self, x: int) -> int:\n        return x + 1\nprint(f(C()))\nprint(sorted([3,1,2], key=C()))\n").is_empty());
    assert!(err_codes("import tempfile, os\np: str = os.path.join(tempfile.gettempdir(), \"tyq1.bin\")\nconst mode: str = \"r\"\ndef g(mode: str) -> None:\n    with open(p, mode) as f:\n        s: str = f.read()\n        print(s.upper())\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_232_233_235_236()
{
    assert!(err_codes("const xs: list[int | float] = [1, 2.0]\nprint(list(map(float.is_integer, xs)))\n").contains(&"TY204".to_string()));
    assert!(err_codes("const xs: list[int | float] = [1, 2.0]\nprint(sorted(xs, key=float.hex))\n").contains(&"TY204".to_string()));
    assert!(err_codes("const xs: list[float] = [1.5]\nprint(sorted(xs, key=len))\n").contains(&"TY204".to_string()));
    assert!(err_codes("const xs: list[int] = [1]\nprint(list(map(len, xs)))\n").contains(&"TY204".to_string()));
    assert!(err_codes("class Cnt:\n    def __iter__(self) -> Cnt:\n        return self\n    def __next__(self) -> int:\n        raise StopIteration\nasync def main() -> None:\n    async for x in Cnt():\n        print(x)\nimport asyncio\nasyncio.run(main())\n").contains(&"TY204".to_string()));
    assert!(err_codes("from collections.abc import Iterable\nclass It:\n    n: int\n    def __init__(self) -> None:\n        self.n = 0\n    def __iter__(self) -> It:\n        return self\n    def __next__(self) -> str:\n        self.n += 1\n        if self.n > 2:\n            raise StopIteration\n        return \"a\"\ndef total(xs: Iterable[str]) -> int:\n    return len(list(xs))\nprint(total(It()))\nprint(\",\".join(It()))\n").is_empty());
    assert!(err_codes("def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\ndef outer[U](ys: list[U]) -> list[U]:\n    return srt(ys)\nclass N:\n    pass\nprint(outer([N(), N()]))\n").contains(&"TY204".to_string()));
    assert!(err_codes("const ys: list[object] = [1, \"a\"]\nprint(sorted(ys))\n").contains(&"TY204".to_string()));
    assert!(err_codes("class A:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __lt__(self, o: int) -> bool:\n        return self.v < o\nconst xs = [A(1), A(2)]\nprint(max(xs).v)\nxs.sort()\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass\n@dataclass(order=True)\nclass V[T]:\n    a: T\nprint(sorted([V(2), V(\"a\")]))\n").contains(&"TY204".to_string()));
    assert!(err_codes("from dataclasses import dataclass\n@dataclass(order=True)\nclass A:\n    x: int\n@dataclass(order=True)\nclass B:\n    a: A\nprint(B(A(1)) < B(A(2)))\nprint(sorted([B(A(2)), B(A(1))]))\n").is_empty());
    assert!(err_codes("class A:\n    def __add__(self, o: A, extra: int) -> A:\n        return o\nprint(A() + A())\n").contains(&"TY204".to_string()));
    assert!(err_codes("class B:\n    def __getitem__(self, i: int, j: int) -> int:\n        return i\nconst b = B()\nprint(b[1])\n").contains(&"TY204".to_string()));
    assert!(err_codes("class C:\n    def __len__(self) -> float:\n        return 1.5\nif C():\n    print(\"x\")\n").contains(&"TY204".to_string()));
}

#[test]
fn issue_253_and_260_ordering_msg_and_expected_default()
{
    let ms = err_msgs("const ys: list[object] = [1, \"a\"]\nprint(sorted(ys))\n");
    assert!(ms.iter().any(|(c, m)| c == "TY204" && m.contains("Cannot order elements of type 'object' in sorted()") && !m.contains("'unknown'")));
    assert!(err_msgs("const ys: list[object] = [1, \"a\"]\nys.sort()\n").iter().any(|(c, m)| c == "TY204" && m.contains("Cannot order elements of type 'object' in list.sort()")));
    assert!(err_msgs("const ys: list[object] = [1, \"a\"]\nprint(min(ys))\n").iter().any(|(c, m)| c == "TY204" && m.contains("'object'")));
    assert!(err_msgs("const ys: list[object] = [1, \"a\"]\nprint(max(ys))\n").iter().any(|(c, m)| c == "TY204" && m.contains("'object'")));
    assert!(err_msgs("def to_obj(x: int) -> object:\n    return x\nconst xs: list[int] = [1, 2]\nprint(sorted(xs, key=to_obj))\n").iter().any(|(c, m)| c == "TY204" && m.contains("Cannot order elements of type 'object' in sorted()")));
    assert!(err_msgs("def srt[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nconst ys: list[object] = [1, \"a\"]\nprint(srt(ys))\n").iter().any(|(c, m)| c == "TY204" && m.contains("'object'")));
    assert!(err_msgs("const ys: list[unknown] = [1, \"a\"]\nprint(sorted(ys))\n").iter().any(|(c, m)| c == "TY204" && m.contains("Cannot order elements of type 'unknown' in sorted()")));
    assert!(err_codes("const ys: list[object] = [1, \"a\"]\nprint(sorted(ys, key=str))\n").is_empty());
    assert!(err_codes("def f(x: object) -> None:\n    if isinstance(x, int):\n        print(x + 1)\n").is_empty());

    assert_ok_run_no_ruff("i260_r1", "def f(d: dict[str, list[int]]) -> list[int]:\n    return d.pop(\"z\", [])\nprint(f({}))\n", &["[]"]);
    assert_ok_run_no_ruff("i260_r2", "def f(d: dict[str, list[float]]) -> list[float]:\n    return d.pop(\"z\", [1, 2])\nprint(f({}))\n", &["[1, 2]"]);
    assert_ok_run_no_ruff("i260_r3", "from typing import Callable\ndef f(d: dict[str, Callable[[int], int]]) -> int:\n    return d.pop(\"z\", lambda x: x + 1)(2)\nprint(f({}))\n", &["3"]);
    assert_ok_run_no_ruff("i260_tern", "def f(d: dict[str, list[int]], b: bool) -> list[int]:\n    return d.pop(\"z\", [] if b else [1])\nprint(f({}, True), f({}, False))\n", &["[] [1]"]);
    assert_ok_run_no_ruff("i260_get", "def f(d: dict[str, list[int]]) -> list[int]:\n    return d.get(\"z\", [])\nprint(f({}))\n", &["[]"]);
    assert_ok_run_no_ruff("i260_none", "def f(d: dict[str, int]) -> int | None:\n    return d.pop(\"z\", None)\nprint(f({}))\n", &["None"]);
    assert_ok_run_no_ruff("i260_dict", "def f(d: dict[str, dict[str, int]]) -> dict[str, int]:\n    return d.pop(\"z\", {})\nprint(f({}))\n", &["{}"]);
    assert_ok_run_no_ruff("i260_set", "def f(d: dict[str, set[int]]) -> set[int]:\n    return d.pop(\"z\", set())\nprint(len(f({})))\n", &["0"]);
}
