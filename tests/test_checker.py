"""Unit tests for the Tython binder and strict static type checker."""

from tython.binder import bind_module
from tython.checker import check_source
from tython.parser import parse_source
from tython.typesys import TypedDictShape


def _codes(src: str) -> list[str]:
    """Return sorted diagnostic codes produced by check_source(src)."""
    return [d.code for d in check_source(src, "test.typy").diagnostics]


def test_valid_program_and_inferred_tables() -> None:
    """Valid typed code passes with zero diagnostics and populates var_types/expr_types."""
    src = (
        "type User = {\"id\": int, \"bio\"?: str}\n"
        "const BASE: int = 10\n"
        "let count = 1\n"
        "count += 2\n"
        "def identity[T](x: T) -> T:\n"
        "    return x\n"
        "class Box:\n"
        "    val: int\n"
        "    def __init__(self, v: int):\n"
        "        self.val = v\n"
        "    def label(self, prefix: str) -> str:\n"
        "        return f\"{prefix}:{self.val}\"\n"
        "const nums: list[int] = [x * 2 for x in [1, 2, 3] if x > 0]\n"
        "const b = Box(identity(42))\n"
        "const msg: str = b.label(\"id\")\n"
        "const u: User = {\"id\": 1}\n"
        "const uid: int = u[\"id\"]\n"
    )
    res = check_source(src, "ok.typy")
    assert res.diagnostics == ()
    assert isinstance(res.type_env["User"], TypedDictShape)
    assert len(res.var_types) >= 5
    assert len(res.expr_types) >= 10


def test_immutability_undeclared_and_type_mismatch() -> None:
    """Reject const reassignment, undeclared assign, duplicate local, and let mismatch."""
    assert _codes("const x = 1\nx = 2\n") == ["TY203"]
    assert _codes("const x = 1\nx += 1\n") == ["TY203"]
    assert _codes("x = 1\n") == ["TY202"]
    assert _codes("let x: int = 1\nlet x: int = 2\n") == ["TY101"]
    assert _codes("let x: int = 1\nx = \"no\"\n") == ["TY204"]
    assert _codes("let x: int = True\n") == ["TY204"]


def test_no_implicit_any_annotations() -> None:
    """Require param, return, *args/**kwargs, and empty container annotations (TY201)."""
    assert _codes("def f(x) -> int:\n    return 1\n") == ["TY201"]
    assert _codes("def f(x: int):\n    return x\n") == ["TY201"]
    assert _codes("def f(*args, **kwargs) -> None:\n    pass\n") == ["TY201", "TY201"]
    assert _codes("const xs = []\n") == ["TY201"]
    assert _codes("const d = {}\n") == ["TY201"]
    assert _codes("const xs: list[int] = []\n") == []


def test_unknown_isolation_and_isinstance_narrowing() -> None:
    """Reject operations on unknown unless narrowed via isinstance."""
    bad = "def f(x: unknown) -> int:\n    return x + 1\n"
    assert _codes(bad) == ["TY205"]
    assert _codes("def f(x: unknown) -> unknown:\n    return x.foo\n") == ["TY205"]

    good = (
        "from ext import load\n"
        "def parse(raw: unknown) -> int:\n"
        "    if isinstance(raw, int):\n"
        "        return raw + 1\n"
        "    if isinstance(raw, str):\n"
        "        return len(raw)\n"
        "    return 0\n"
    )
    assert _codes(good) == []
    assert _codes("from ext import load\nconst x = load()\n") == ["TY205"]


def test_strict_none_and_control_flow_narrowing() -> None:
    """Reject unnarrowed T | None; allow is not None, early return, and literal == narrowing."""
    assert _codes("def f(s: str | None) -> int:\n    return len(s)\n") == ["TY206"]
    assert _codes("def f(x: int | None) -> int:\n    return x + 1\n") == ["TY206"]

    good_if = (
        "def f(s: str | None) -> int:\n"
        "    if s is not None:\n"
        "        return len(s)\n"
        "    return 0\n"
    )
    assert _codes(good_if) == []

    good_early = (
        "def f(x: int | None) -> int:\n"
        "    if x is None:\n"
        "        return 0\n"
        "    return x + 1\n"
    )
    assert _codes(good_early) == []

    lit_narrow = (
        "def handle(mode: Literal[\"a\", \"b\"] | int) -> int:\n"
        "    if mode == \"a\":\n"
        "        const s: Literal[\"a\"] = mode\n"
        "        return len(s)\n"
        "    if isinstance(mode, int):\n"
        "        return mode + 1\n"
        "    const b: Literal[\"b\"] = mode\n"
        "    return len(b)\n"
    )
    assert _codes(lit_narrow) == []


def test_safe_dict_and_typed_dict_indexing_and_excess() -> None:
    """Enforce safe dict indexing, TypedDict optional keys, .get(), and excess props."""
    assert _codes("def f(d: dict[str, int]) -> int:\n    return d[\"a\"]\n") == ["TY207"]
    good_dict = (
        "def f(d: dict[str, int], k: str) -> int:\n"
        "    const maybe: int | None = d.get(k)\n"
        "    if k in d:\n"
        "        return d[k]\n"
        "    return 0 if maybe is None else maybe\n"
    )
    assert _codes(good_dict) == []

    shape_hdr = "type User = {\"id\": int, \"nick\"?: str}\n"
    assert _codes(shape_hdr + "def f(u: User) -> str:\n    return u[\"nick\"]\n") == ["TY207"]
    assert _codes(shape_hdr + "def f(u: User) -> int:\n    return u[\"nope\"]\n") == ["TY207"]
    assert _codes(shape_hdr + "const u: User = {\"id\": 1, \"extra\": True}\n") == ["TY209"]
    good_shape = (
        shape_hdr
        + "def f(u: User) -> str:\n"
        + "    const g: str | None = u.get(\"nick\")\n"
        + "    if \"nick\" in u:\n"
        + "        return u[\"nick\"]\n"
        + "    return g if g is not None else \"anon\"\n"
    )
    assert _codes(good_shape) == []


def test_structural_interface_conformance() -> None:
    """Class without inheritance satisfies InterfaceType structurally."""
    good = (
        "interface Greeter:\n"
        "    name: str\n"
        "    def greet(self, prefix: str) -> str:\n"
        "        ...\n"
        "class Person:\n"
        "    name: str\n"
        "    def __init__(self, n: str):\n"
        "        self.name = n\n"
        "    def greet(self, prefix: str) -> str:\n"
        "        return prefix + self.name\n"
        "def welcome(g: Greeter) -> str:\n"
        "    return g.greet(\"hi \")\n"
        "const out: str = welcome(Person(\"ada\"))\n"
    )
    assert _codes(good) == []
    bad = good.replace(
        "def greet(self, prefix: str) -> str:", "def greet(self, prefix: int) -> str:"
    )
    bad = bad.replace("return prefix + self.name", "return self.name")
    assert "TY204" in _codes(bad)


def test_missing_return_forbidden_constructs_and_binder() -> None:
    """Check TY208 missing return, TY301 forbidden calls, TY302 bare except, and binder."""
    missing = "def f(x: int) -> int:\n    if x > 0:\n        return x\n"
    assert _codes(missing) == ["TY208"]
    assert _codes("const a = eval(\"1\")\n") == ["TY301"]
    assert _codes("def f(o: list[int]) -> None:\n    setattr(o, \"x\", 1)\n") == ["TY301"]
    assert _codes("def f(o: list[int]) -> None:\n    getattr(o, \"x\")\n") == ["TY301"]
    bad_try = "try:\n    pass\nexcept:\n    pass\n"
    assert _codes(bad_try) == ["TY302"]

    rec = "type Node = {\"val\": int, \"next\": Node | None}\n"
    bres = bind_module(parse_source(rec, "rec.typy"), "rec.typy")
    assert bres.diagnostics == ()
    assert isinstance(bres.type_env["Node"], TypedDictShape)
    assert _codes("def f() -> int:\n    return 1\ndef f() -> int:\n    return 2\n") == ["TY101"]
    assert _codes("const x: NoSuchType = 1\n") == ["TY102"]
    assert _codes("const x: int") == ["TY001"]

    excess_call = (
        "type Opt = {\"a\": int}\n"
        "def take(o: Opt) -> Opt:\n"
        "    return {\"a\": 1, \"z\": 2}\n"
        "take({\"a\": 1, \"b\": 2})\n"
    )
    assert _codes(excess_call) == ["TY209", "TY209"]
    dc_src = (
        "@dataclass\nclass Pt:\n    x: int\n    y: int\n"
        "const p = Pt(1, 2)\n"
        "let total: int = 0\n"
        "for n in [p.x, p.y]:\n    total += n\n"
    )
    assert _codes(dc_src) == []
