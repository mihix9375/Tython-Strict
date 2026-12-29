//! Expression, call, builtin, lambda, `open()`, and user-dunder regressions (#64–#165).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes};

#[test]
fn test_issue_64_69_72_74_75_79_80_84_88_93()
{
    assert_ok_run("iss64", "print(\"a\", end=\"\")\nprint(1, 2, sep=\"-\", flush=True)\n", &["a1-2"]);
    assert_ok_run_no_ruff("iss69_dict", "const a: dict[str, int] = {}\nconst b: dict[str, int] = {\"k\": 1}\nconst c: dict[str, int] = {**(a or b)}\nprint(c.get(\"k\"))\n", &["1"]);
    assert!(codes("with 5 as x:\n    print(x)\n").contains(&"TY204".to_string()));
    assert!(codes("def f(a: int, b: str) -> str:\n    return b\nconst xs: list[str] = [\"a\", \"b\"]\nf(*xs)\n").contains(&"TY204".to_string()));
    assert!(codes("class A:\n    pass\nconst a: A = A()\na()\n").contains(&"TY204".to_string()));
    assert!(codes("def f(x: float, xs: list[int]) -> int:\n    if x == 1:\n        return xs[x]\n    return 0\n").contains(&"TY204".to_string()));
    assert!(codes("const xs: list[int] = [1]\nfor xs[0] in [\"bad\"]:\n    pass\n").contains(&"TY204".to_string()));
    assert!(codes("print(sorted([2, \"a\"]))\n").contains(&"TY204".to_string()));
    assert!(codes("const b: bool = 1 in \"abc\"\n").contains(&"TY204".to_string()));
    assert!(codes("const b: bool = issubclass(1, int)\n").contains(&"TY204".to_string()));
    let open_src = "import tempfile, os\nconst p: str = os.path.join(tempfile.gettempdir(), \"tython_iss88.txt\")\nwith open(p, \"w\") as f:\n    f.write(\"hello\")\nwith open(p, \"r\") as f:\n    print(f.read())\nos.remove(p)\n";
    assert_ok_run_no_ruff("iss88", open_src, &["hello"]);
    assert_ok_run_no_ruff("iss93", "const f = lambda x=1: x + 1\nprint(f(), f(4), (lambda y: y * 2)(3))\n", &["2 5 6"]);
}

#[test]
fn test_issue_95_97_107_108_117_118()
{
    assert_ok_run_no_ruff("iss95", "let n: int = 1\nwhile n > 0:\n    n -= 1\nelse:\n    print(\"done\")\n", &["done"]);
    let s97 = "const d = {\"a\": 1} | {\"b\": 2}\nconst da: dict[str, int] = {\"a\": 1}\nconst db: dict[str, int] = {\"b\": 2}\nconst dc: dict[str, int] = da | db\nconst s: set[int] = {1, 2} - {2}\nprint(\"7\".zfill(3), \"{}\".format(1), d[\"b\"], dc.get(\"b\"), len(s))\n";
    assert_ok_run_no_ruff("iss97", s97, &["007 1 2 2 1"]);
    assert!(codes("const f = lambda a=1, b: b\n").contains(&"TY001".to_string()));
    assert!(codes("const m = max(\"a\", 2)\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("iss117", "const d: dict[str, int] = {\"a\": 1, \"b\": 2}\nfor k, v in d.items():\n    print(k, d[k], v)\n", &["a 1 1"]);
    assert_ok_run("iss118", "const xs = sorted([3, 1, 2], key=lambda x: -x)\nprint(xs[0])\n", &["3"]);
}

#[test]
fn test_issue_127_128_129_134_137_138_161_165()
{
    assert_ok_run("iss127_max", "print(max((1, 2), (3, 4)), max([1], [2]), max(True, 2))\n", &["(3, 4) [2] 2"]);
    assert_ok_run("iss127_sort", "print(sorted([(2, 1), (1, 3)]))\n", &["[(1, 3), (2, 1)]"]);
    assert_eq!(codes("print(max(\"a\", 2))\n"), vec!["TY204"]);
    assert_ok_run_no_ruff("iss128_lt", "class V:\n    n: int\n    def __init__(self, n: int) -> None:\n        self.n = n\n    def __lt__(self, o: V) -> bool:\n        return self.n < o.n\nprint(sorted([V(2), V(1)])[0].n, min(V(2), V(1)).n)\n", &["1 1"]);
    assert_ok_run_no_ruff("iss128_dc", "from dataclasses import dataclass\n@dataclass(order=True)\nclass P:\n    x: int\nprint(sorted([P(3), P(1)])[0].x, P(1) < P(2))\n", &["1 True"]);
    assert_ok_run("iss129", "def mx[T](xs: list[T]) -> T:\n    return max(xs)\ndef st[T](xs: list[T]) -> list[T]:\n    return sorted(xs)\nprint(mx([1, 2]), st([\"b\", \"a\"]))\n", &["2 ['a', 'b']"]);
    assert_ok_run("iss134", "class C:\n    def __call__(self, x: int) -> int:\n        return -x\nconst c: C = C()\nprint(sorted([1, 3], key=c))\n", &["[3, 1]"]);
    let bin_open = "import os, tempfile\nconst p: str = os.path.join(tempfile.gettempdir(), \"tyh_f07_reg.bin\")\nwith open(p, \"wb\") as f:\n    f.write(b\"abc\")\nwith open(p, \"rb\") as g:\n    const data: bytes = g.read()\n    print(data.decode())\nos.remove(p)\n";
    assert_ok_run_no_ruff("iss137", bin_open, &["abc"]);
    assert!(codes("with open(\"x.bin\", \"wb\") as f:\n    f.write(\"text\")\n").contains(&"TY204".to_string()));
    assert!(codes("print(\"a\", file=\"out.txt\")\nprint(\"b\", file=3)\n").iter().filter(|c| *c == "TY204").count() >= 2);
    assert_ok_run("iss138_ok", "import sys\nprint(\"hi\", file=sys.stdout)\nprint(\"ok\", file=None)\n", &["hi", "ok"]);
    assert_ok_run("iss161", "class N:\n    v: int\n    def __init__(self, v: int) -> None:\n        self.v = v\n    def __add__(self, o: N) -> N:\n        return N(self.v + o.v)\n    def __len__(self) -> int:\n        return self.v\n    def __getitem__(self, i: int) -> int:\n        return i\nprint((N(1) + N(2)).v, len(N(3)), N(2)[1])\n", &["3 3 1"]);
    assert_ok_run("iss165", "const xs: list[str] = [\"a\", \"B\"]\nprint(sorted(xs, key=str.lower))\nprint(list(map(str.upper, xs)))\n", &["['a', 'B']", "['A', 'B']"]);
}
