//! Core expression, dict/TypedDict, structural interface, forbidden constructs, and scalar-method tests.

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes, err_msgs};
use tython::analysis::checker::check_source;
use tython::types::TType;

#[test]
fn test_valid_program_and_inferred_tables()
{
    let src = concat!(
        "type User = {\"id\": int, \"bio\"?: str}\nconst BASE: int = 10\nlet count = 1\ncount += 2\n",
        "def identity[T](x: T) -> T:\n    return x\n",
        "class Box:\n    val: int\n    def __init__(self, v: int):\n        self.val = v\n",
        "    def label(self, prefix: str) -> str:\n        return f\"{prefix}:{self.val}\"\n",
        "const nums: list[int] = [x * 2 for x in [1, 2, 3] if x > 0]\n",
        "const b = Box(identity(42))\nconst msg: str = b.label(\"id\")\n",
        "const u: User = {\"id\": 1}\nconst uid: int = u[\"id\"]\n",
    );
    let res = check_source(src, "ok.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert!(matches!(res.type_env.get("User"), Some(TType::TypedDict(_))));
    assert!(res.var_types.len() >= 5 && res.expr_types.len() >= 10);
}

#[test]
fn test_immutability_undeclared_and_type_mismatch()
{
    assert_eq!(err_codes("const x = 1\nx = 2\n"), vec!["TY203"]);
    assert_eq!(err_codes("const x = 1\nx += 1\n"), vec!["TY203"]);
    assert_eq!(err_codes("x = 1\n"), vec!["TY202"]);
    assert_eq!(err_codes("let x: int = 1\nlet x: int = 2\n"), vec!["TY101"]);
    assert_eq!(err_codes("let x: int = 1\nx = \"no\"\n"), vec!["TY204"]);
    assert_eq!(err_codes("let x: int = True\n"), vec!["TY204"]);
}

#[test]
fn test_no_implicit_any_annotations()
{
    assert_eq!(err_codes("def f(x) -> int:\n    return 1\n"), vec!["TY201"]);
    assert_eq!(err_codes("def f(x: int):\n    return x\n"), vec!["TY201"]);
    assert_eq!(err_codes("def f(*args, **kwargs) -> None:\n    pass\n"), vec!["TY201", "TY201"]);
    assert_eq!(err_codes("const xs = []\n"), vec!["TY201"]);
    assert_eq!(err_codes("const d = {}\n"), vec!["TY201"]);
    assert!(err_codes("const xs: list[int] = []\n").is_empty());
}

#[test]
fn test_safe_dict_and_typed_dict_indexing_and_excess()
{
    assert_eq!(err_codes("def f(d: dict[str, int]) -> int:\n    return d[\"a\"]\n"), vec!["TY207"]);
    assert!(err_codes("def f(d: dict[str, int], k: str) -> int:\n    const maybe: int | None = d.get(k)\n    if k in d:\n        return d[k]\n    return 0 if maybe is None else maybe\n").is_empty());
    let hdr = "type User = {\"id\": int, \"nick\"?: str}\n";
    assert_eq!(err_codes(&format!("{hdr}def f(u: User) -> str:\n    return u[\"nick\"]\n")), vec!["TY207"]);
    assert_eq!(err_codes(&format!("{hdr}def f(u: User) -> int:\n    return u[\"nope\"]\n")), vec!["TY207"]);
    assert_eq!(err_codes(&format!("{hdr}const u: User = {{\"id\": 1, \"extra\": True}}\n")), vec!["TY209"]);
    assert!(err_codes(&format!("{hdr}def f(u: User) -> str:\n    const g: str | None = u.get(\"nick\")\n    if \"nick\" in u:\n        return u[\"nick\"]\n    return g if g is not None else \"anon\"\n")).is_empty());
}

#[test]
fn test_structural_interface_conformance()
{
    let good = "interface Greeter:\n    name: str\n    def greet(self, prefix: str) -> str:\n        ...\nclass Person:\n    name: str\n    def __init__(self, n: str):\n        self.name = n\n    def greet(self, prefix: str) -> str:\n        return prefix + self.name\ndef welcome(g: Greeter) -> str:\n    return g.greet(\"hi \")\nconst out: str = welcome(Person(\"ada\"))\n";
    assert!(err_codes(good).is_empty());
    let bad = good.replace("def greet(self, prefix: str) -> str:", "def greet(self, prefix: int) -> str:").replace("return prefix + self.name", "return self.name");
    assert!(err_codes(&bad).contains(&"TY204".to_string()));
}

#[test]
fn test_missing_return_forbidden_constructs_excess_and_dataclass()
{
    assert_eq!(err_codes("def f(x: int) -> int:\n    if x > 0:\n        return x\n"), vec!["TY208"]);
    assert_eq!(err_codes("const a = eval(\"1\")\n"), vec!["TY301"]);
    assert_eq!(err_codes("def f(o: list[int]) -> None:\n    setattr(o, \"x\", 1)\n"), vec!["TY301"]);
    assert_eq!(err_codes("def f(o: list[int]) -> None:\n    getattr(o, \"x\")\n"), vec!["TY301"]);
    assert_eq!(err_codes("try:\n    pass\nexcept:\n    pass\n"), vec!["TY302"]);
    assert_eq!(err_codes("def f() -> int:\n    return 1\ndef f() -> int:\n    return 2\n"), vec!["TY101"]);
    assert_eq!(err_codes("const x: NoSuchType = 1\n"), vec!["TY102"]);
    assert_eq!(err_codes("const x: int"), vec!["TY001"]);
    assert_eq!(err_codes("type Opt = {\"a\": int}\ndef take(o: Opt) -> Opt:\n    return {\"a\": 1, \"z\": 2}\ntake({\"a\": 1, \"b\": 2})\n"), vec!["TY209", "TY209"]);
    assert!(err_codes("@dataclass\nclass Pt:\n    x: int\n    y: int\nconst p = Pt(1, 2)\nlet total: int = 0\nfor n in [p.x, p.y]:\n    total += n\n").is_empty());
}

#[test]
fn str_encode_decode_alignment_and_dict_pop()
{
    let ok = "const b1: bytes = \"hi\".encode()\nconst b2: bytes = \"hi\".encode(\"utf-8\")\nconst b3: bytes = \"hi\".encode(\"utf-8\", \"ignore\")\nconst s1: str = b2.decode()\nconst s2: str = b2.decode(\"utf-8\", \"strict\")\nconst pad: str = \"a\".ljust(4) + \"|\" + \"b\".rjust(4, \"0\") + \"|\" + \"c\".center(5, \"-\")\nprint(s1, s2, len(b1) + len(b3), pad)\n";
    assert_ok_run_no_ruff("dogfood_str", ok, &["hi hi 4 a   |000b|--c--"]);
    assert!(err_codes("const x = \"a\".encode(123)\n").contains(&"TY204".to_string()));
    assert!(err_codes("const x = \"a\".ljust(\"4\")\n").contains(&"TY204".to_string()));
    assert!(err_codes("const x = b\"a\".decode(1)\n").contains(&"TY204".to_string()));
    assert_ok_run_no_ruff("dogfood_pop", "let d: dict[str, int] = {\"a\": 1, \"b\": 2}\nconst x: int = d.pop(\"a\")\nconst y: int | None = d.pop(\"z\", None)\nconst z: int | str = d.pop(\"b\", \"missing\")\nprint(x, y, z)\n", &["1 None 2"]);
    assert!(err_codes("def f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        const _v = d.pop(\"a\", None)\n        return d[\"a\"]\n    return 0\n").contains(&"TY207".to_string()), "{:?}", err_msgs("def f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        const _v = d.pop(\"a\", None)\n        return d[\"a\"]\n    return 0\n"));
    assert!(err_codes("def f(d: dict[str, int]) -> int | None:\n    return d.pop(123, None)\n").contains(&"TY204".to_string()));
}

#[test]
fn test_issue_20_26_27_28_29_35_36_39_46_55_56_59()
{
    assert_ok_run("iss20", "let a: int = abs(-3)\nlet e: int = round(2.5)\nlet g: float = round(2.5, 1)\nprint(a, e, g)\n", &["3 2 2.5"]);
    assert_eq!(codes("const d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    d.pop(\"k\")\n    print(d[\"k\"])\n"), vec!["TY207"]);
    assert_eq!(codes("const d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    d.clear()\n    print(d[\"k\"])\n"), vec!["TY207"]);
    assert_eq!(codes("const d: dict[str, int] = {}\nd[\"x\"] += 1\n"), vec!["TY207"]);
    assert_eq!(codes("const s: list[str] = [\"a\"]\ns[0] -= \"b\"\n"), vec!["TY204"]);
    assert!(codes("class A:\n    public n: int\n    def __init__(self) -> None:\n        self.n = 4\nconst a: A = A()\na.n /= 3\n").contains(&"TY204".to_string()));
    assert_eq!(codes("const xs: list[int] = range(3)\n"), vec!["TY204"]);
    assert_eq!(codes("const d: dict[str, int] = {\"a\": 1}\nconst ks: list[str] = d.keys()\n"), vec!["TY204"]);
    assert_eq!(codes("const z: list[tuple[int, int]] = zip([1], [2])\n"), vec!["TY204"]);
    assert_eq!(codes("const g: list[int] = (x for x in [1, 2])\n"), vec!["TY204"]);
    assert!(!codes("const g = (x for x in [1, 2])\nprint(len(g))\n").is_empty());
    assert_ok_run("iss28_ok", "const r = range(3)\nprint(len(r), r[2], [x for x in zip([1], [2])])\n", &["3 2 [(1, 2)]"]);
    assert_eq!(codes("const n: int = 2 ** -1\n"), vec!["TY204"]);
    assert_ok_run("iss29_ok", "const n: int = 2 ** 3\nconst f: int | float = 2 ** -1\nprint(n, f)\n", &["8 0.5"]);
    assert_eq!(codes("async def g() -> int:\n    return 1\nconst n: int = g()\n"), vec!["TY204"]);
    assert_ok_run("iss35", "import asyncio\nasync def g() -> int:\n    return 21\nasync def f() -> int:\n    return (await g()) * 2\nprint(asyncio.run(f()))\n", &["42"]);
    assert_eq!(codes("def f() -> int:\n    raise \"x\"\n"), vec!["TY204"]);
    assert_eq!(codes("def f() -> int:\n    raise 5\n"), vec!["TY204"]);
    assert_eq!(codes("class A:\n    def f(self, x: int) -> int:\n        return x\nprint(A.f(1))\n"), vec!["TY204", "TY204"]);
    assert_ok_run("iss39", "class A:\n    def f(self, x: int) -> int:\n        return x\nprint(A.f(A(), 7))\n", &["7"]);
    assert_eq!(codes("break\n"), vec!["TY204"]);
    assert_eq!(codes("def f() -> None:\n    continue\n"), vec!["TY204"]);
    assert_ok_run_no_ruff("iss55", "def f(x: int | float) -> float:\n    return x + 1\nprint(f(1), f(2.5))\n", &["2 3.5"]);
    assert_ok_run("iss56", "def show(e: Exception) -> str:\n    return str(e)\nprint(show(ValueError(\"a\")))\n", &["a"]);
    assert!(codes("def stop(e: StopIteration) -> None:\n    pass\n").is_empty());
    assert_eq!(codes("const d = dict()\n"), vec!["TY201"]);
    assert_ok_run_no_ruff("iss59_dict0", "const d0: dict[str, int] = dict()\nprint(d0)\n", &["{}"]);
    assert_ok_run("iss59", "const tup: tuple[int, int] = (1, 2)\nconst xs: list[int] = [1]\nconst pairs: list[tuple[str, int]] = [(\"a\", 1)]\nconst d1 = dict(pairs)\nprint(max(1, 2), min(1, 2), sum([1, 2]))\nprint(list(tup), set(xs), tuple(xs), d1.get(\"a\"))\nconst it = iter([7, 8])\nprint(next(it), pow(2, 3), divmod(7, 3))\n", &["2 1 3", "[1, 2] {1} (1,) 1", "7 8 (2, 1)"]);
}
