//! Integration tests for the Tython strict static type checker.

use tython::analysis::checker::check_source;
use tython::types::TType;

fn codes(src: &str) -> Vec<String>
{
    check_source(src, "test.typy").diagnostics.into_iter()
        .filter(|d| d.severity == tython::diagnostics::Severity::Error)
        .map(|d| d.code).collect()
}

#[test]
fn test_valid_program_and_inferred_tables()
{
    let src = concat!(
        "type User = {\"id\": int, \"bio\"?: str}\n",
        "const BASE: int = 10\n",
        "let count = 1\n",
        "count += 2\n",
        "def identity[T](x: T) -> T:\n    return x\n",
        "class Box:\n",
        "    val: int\n",
        "    def __init__(self, v: int):\n        self.val = v\n",
        "    def label(self, prefix: str) -> str:\n        return f\"{prefix}:{self.val}\"\n",
        "const nums: list[int] = [x * 2 for x in [1, 2, 3] if x > 0]\n",
        "const b = Box(identity(42))\n",
        "const msg: str = b.label(\"id\")\n",
        "const u: User = {\"id\": 1}\n",
        "const uid: int = u[\"id\"]\n",
    );
    let res = check_source(src, "ok.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert!(matches!(res.type_env.get("User"), Some(TType::TypedDict(_))));
    assert!(res.var_types.len() >= 5);
    assert!(res.expr_types.len() >= 10);
}

#[test]
fn test_immutability_undeclared_and_type_mismatch()
{
    assert_eq!(codes("const x = 1\nx = 2\n"), vec!["TY203"]);
    assert_eq!(codes("const x = 1\nx += 1\n"), vec!["TY203"]);
    assert_eq!(codes("x = 1\n"), vec!["TY202"]);
    assert_eq!(codes("let x: int = 1\nlet x: int = 2\n"), vec!["TY101"]);
    assert_eq!(codes("let x: int = 1\nx = \"no\"\n"), vec!["TY204"]);
    assert_eq!(codes("let x: int = True\n"), vec!["TY204"]);
}

#[test]
fn test_no_implicit_any_annotations()
{
    assert_eq!(codes("def f(x) -> int:\n    return 1\n"), vec!["TY201"]);
    assert_eq!(codes("def f(x: int):\n    return x\n"), vec!["TY201"]);
    assert_eq!(codes("def f(*args, **kwargs) -> None:\n    pass\n"), vec!["TY201", "TY201"]);
    assert_eq!(codes("const xs = []\n"), vec!["TY201"]);
    assert_eq!(codes("const d = {}\n"), vec!["TY201"]);
    assert!(codes("const xs: list[int] = []\n").is_empty());
}

#[test]
fn test_unknown_isolation_and_isinstance_narrowing()
{
    assert_eq!(codes("def f(x: unknown) -> int:\n    return x + 1\n"), vec!["TY205"]);
    assert_eq!(codes("def f(x: unknown) -> unknown:\n    return x.foo\n"), vec!["TY205"]);
    let good = concat!(
        "from ext import load\n",
        "def parse(raw: unknown) -> int:\n",
        "    if isinstance(raw, int):\n        return raw + 1\n",
        "    if isinstance(raw, str):\n        return len(raw)\n",
        "    return 0\n",
    );
    assert!(codes(good).is_empty());
    assert_eq!(codes("from ext import load\nconst x = load()\n"), vec!["TY205"]);
}

#[test]
fn test_strict_none_and_control_flow_narrowing()
{
    assert_eq!(codes("def f(s: str | None) -> int:\n    return len(s)\n"), vec!["TY206"]);
    assert_eq!(codes("def f(x: int | None) -> int:\n    return x + 1\n"), vec!["TY206"]);
    let good_if = "def f(s: str | None) -> int:\n    if s is not None:\n        return len(s)\n    return 0\n";
    assert!(codes(good_if).is_empty());
    let good_early = "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    return x + 1\n";
    assert!(codes(good_early).is_empty());

    let lit_narrow = concat!(
        "def handle(mode: Literal[\"a\", \"b\"] | int) -> int:\n",
        "    if mode == \"a\":\n",
        "        const s: Literal[\"a\"] = mode\n",
        "        return len(s)\n",
        "    if isinstance(mode, int):\n        return mode + 1\n",
        "    const b: Literal[\"b\"] = mode\n",
        "    return len(b)\n",
    );
    assert!(codes(lit_narrow).is_empty());
}

#[test]
fn test_safe_dict_and_typed_dict_indexing_and_excess()
{
    assert_eq!(codes("def f(d: dict[str, int]) -> int:\n    return d[\"a\"]\n"), vec!["TY207"]);
    let good_dict = concat!(
        "def f(d: dict[str, int], k: str) -> int:\n",
        "    const maybe: int | None = d.get(k)\n",
        "    if k in d:\n        return d[k]\n",
        "    return 0 if maybe is None else maybe\n",
    );
    assert!(codes(good_dict).is_empty());

    let hdr = "type User = {\"id\": int, \"nick\"?: str}\n";
    assert_eq!(codes(&format!("{hdr}def f(u: User) -> str:\n    return u[\"nick\"]\n")), vec!["TY207"]);
    assert_eq!(codes(&format!("{hdr}def f(u: User) -> int:\n    return u[\"nope\"]\n")), vec!["TY207"]);
    assert_eq!(codes(&format!("{hdr}const u: User = {{\"id\": 1, \"extra\": True}}\n")), vec!["TY209"]);
    let good_shape = format!(
        "{hdr}def f(u: User) -> str:\n    const g: str | None = u.get(\"nick\")\n    \
         if \"nick\" in u:\n        return u[\"nick\"]\n    return g if g is not None else \"anon\"\n"
    );
    assert!(codes(&good_shape).is_empty());
}

#[test]
fn test_structural_interface_conformance()
{
    let good = concat!(
        "interface Greeter:\n    name: str\n    def greet(self, prefix: str) -> str:\n        ...\n",
        "class Person:\n    name: str\n    def __init__(self, n: str):\n        self.name = n\n",
        "    def greet(self, prefix: str) -> str:\n        return prefix + self.name\n",
        "def welcome(g: Greeter) -> str:\n    return g.greet(\"hi \")\n",
        "const out: str = welcome(Person(\"ada\"))\n",
    );
    assert!(codes(good).is_empty());
    let bad = good
        .replace("def greet(self, prefix: str) -> str:", "def greet(self, prefix: int) -> str:")
        .replace("return prefix + self.name", "return self.name");
    assert!(codes(&bad).contains(&"TY204".to_string()));
}

#[test]
fn test_missing_return_forbidden_constructs_excess_and_dataclass()
{
    assert_eq!(codes("def f(x: int) -> int:\n    if x > 0:\n        return x\n"), vec!["TY208"]);
    assert_eq!(codes("const a = eval(\"1\")\n"), vec!["TY301"]);
    assert_eq!(codes("def f(o: list[int]) -> None:\n    setattr(o, \"x\", 1)\n"), vec!["TY301"]);
    assert_eq!(codes("def f(o: list[int]) -> None:\n    getattr(o, \"x\")\n"), vec!["TY301"]);
    assert_eq!(codes("try:\n    pass\nexcept:\n    pass\n"), vec!["TY302"]);
    assert_eq!(codes("def f() -> int:\n    return 1\ndef f() -> int:\n    return 2\n"), vec!["TY101"]);
    assert_eq!(codes("const x: NoSuchType = 1\n"), vec!["TY102"]);
    assert_eq!(codes("const x: int"), vec!["TY001"]);

    let excess = concat!(
        "type Opt = {\"a\": int}\n",
        "def take(o: Opt) -> Opt:\n    return {\"a\": 1, \"z\": 2}\n",
        "take({\"a\": 1, \"b\": 2})\n",
    );
    assert_eq!(codes(excess), vec!["TY209", "TY209"]);

    let dc_src = concat!(
        "@dataclass\nclass Pt:\n    x: int\n    y: int\n",
        "const p = Pt(1, 2)\nlet total: int = 0\nfor n in [p.x, p.y]:\n    total += n\n",
    );
    assert!(codes(dc_src).is_empty());
}
