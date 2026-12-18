"""Unit and end-to-end tests for Tython match / case statements."""

import pytest

from tython.checker import check_source
from tython.diagnostics import TythonError
from tython.emitter import emit_python
from tython.nodes import AssignStmt, MatchStmt, VarDeclStmt
from tython.parser import parse_source


def _codes(src: str) -> list[str]:
    """Return diagnostic codes produced by check_source(src)."""
    return [d.code for d in check_source(src, "test_match.typy").diagnostics]


def test_parse_match_and_soft_keyword() -> None:
    """Parse match/case blocks while preserving 'match = 1' and 'match: int = 1'."""
    mod = parse_source(
        "match = 1\n"
        "match: int = 2\n"
        "match x:\n"
        "    case {'k': 'ok', 'v': v} if v > 0:\n"
        "        return v\n"
        "    case _:\n"
        "        return 0\n"
    )
    assert isinstance(mod.body[0], AssignStmt)
    assert isinstance(mod.body[1], VarDeclStmt)
    assert isinstance(mod.body[2], MatchStmt)
    assert len(mod.body[2].cases) == 2
    assert mod.body[2].cases[0].guard is not None
    assert mod.body[2].cases[1].guard is None


@pytest.mark.parametrize(
    "bad_src",
    [
        "match x:\n    pass\n",
        "match x:\n    case:\n        pass\n",
        "match x: pass\n",
        "match:\n    case _:\n        pass\n",
    ],
)
def test_parse_match_syntax_errors(bad_src: str) -> None:
    """Malformed match/case headers or empty blocks raise TythonError TY001."""
    with pytest.raises(TythonError) as exc:
        parse_source(bad_src, "bad.typy")
    assert exc.value.diagnostics[0].code == "TY001"


def test_tagged_union_exhaustiveness_and_binding() -> None:
    """Tagged union of TypedDictShape checks bindings, dict_keys narrowing, and TY210."""
    base = (
        "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int, \"note\"?: str}\n"
        "type Err = {\"kind\": Literal[\"err\"], \"msg\": str}\n"
        "type Result = Ok | Err\n"
    )
    good = base + (
        "def render(r: Result) -> str:\n"
        "    match r:\n"
        "        case {\"kind\": \"ok\", \"value\": v, \"note\": _}:\n"
        "            const n: str = r[\"note\"]\n"
        "            return f\"{v}:{n}\"\n"
        "        case {\"kind\": \"ok\", \"value\": v}:\n"
        "            return str(v)\n"
        "        case {\"kind\": \"err\", \"msg\": m}:\n"
        "            return m\n"
    )
    assert _codes(good) == []

    missing_err = base + (
        "def render(r: Result) -> str:\n"
        "    match r:\n"
        "        case {\"kind\": \"ok\", \"value\": v}:\n"
        "            return str(v)\n"
        "    return \"fallback\"\n"
    )
    diags = check_source(missing_err, "miss.typy").diagnostics
    assert [d.code for d in diags] == ["TY210"]
    assert "Err" in diags[0].message


def test_bool_literal_optional_and_class_patterns() -> None:
    """Test bool True/False, Literal unions, T | None, and MatchClass exhaustiveness."""
    bool_ok = (
        "def label(b: bool) -> str:\n"
        "    match b:\n"
        "        case True:\n"
        "            return \"yes\"\n"
        "        case False:\n"
        "            return \"no\"\n"
    )
    assert _codes(bool_ok) == []

    bool_miss = (
        "def label(b: bool) -> str:\n"
        "    match b:\n"
        "        case True:\n"
        "            return \"yes\"\n"
        "    return \"no\"\n"
    )
    assert _codes(bool_miss) == ["TY210"]

    lit_ok = (
        "type Dir = Literal[\"n\"] | Literal[\"s\"] | Literal[\"e\"]\n"
        "def step(d: Dir) -> int:\n"
        "    match d:\n"
        "        case \"n\" | \"s\":\n"
        "            return 1\n"
        "        case \"e\":\n"
        "            return 2\n"
    )
    assert _codes(lit_ok) == []

    cls_ok = (
        "class Box:\n"
        "    val: int\n"
        "    def __init__(self, v: int):\n"
        "        self.val = v\n"
        "def inspect_val(x: int | str | Box | None) -> int:\n"
        "    match x:\n"
        "        case None:\n"
        "            return 0\n"
        "        case int() as n:\n"
        "            return n + 1\n"
        "        case str():\n"
        "            return len(x)\n"
        "        case Box(val=v):\n"
        "            return v\n"
    )
    assert _codes(cls_ok) == []


def test_guarded_case_and_sequence_and_missing_return() -> None:
    """Guarded cases do not exhaust; exhaustive returning match satisfies TY208."""
    guarded_incomplete = (
        "def f(b: bool, flag: bool) -> int:\n"
        "    match b:\n"
        "        case True if flag:\n"
        "            return 1\n"
        "        case False:\n"
        "            return 0\n"
        "    return -1\n"
    )
    assert _codes(guarded_incomplete) == ["TY210"]

    non_returning_case = (
        "def f(b: bool) -> int:\n"
        "    match b:\n"
        "        case True:\n"
        "            const x = 1\n"
        "        case False:\n"
        "            return 0\n"
    )
    assert _codes(non_returning_case) == ["TY208"]

    seq_ok = (
        "def pair_sum(p: tuple[int, int]) -> int:\n"
        "    match p:\n"
        "        case [a, b]:\n"
        "            return a + b\n"
    )
    assert _codes(seq_ok) == []


def test_emit_and_execute_tagged_union_match() -> None:
    """Emit Python 3.12 match/case for a tagged union and execute it end-to-end."""
    src = (
        "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int}\n"
        "type Err = {\"kind\": Literal[\"err\"], \"msg\": str}\n"
        "type Result = Ok | Err\n"
        "def describe(r: Result) -> str:\n"
        "    match r:\n"
        "        case {\"kind\": \"ok\", \"value\": v}:\n"
        "            return f\"ok:{v}\"\n"
        "        case {\"kind\": \"err\", \"msg\": m}:\n"
        "            return f\"err:{m}\"\n"
    )
    res = check_source(src, "e2e_match.typy")
    assert res.diagnostics == ()
    py_code = emit_python(res)
    assert "match r:" in py_code
    ns: dict[str, object] = {}
    exec(compile(py_code, "e2e_match.py", "exec"), ns)
    describe = ns["describe"]
    assert callable(describe)
    assert describe({"kind": "ok", "value": 42}) == "ok:42"
    assert describe({"kind": "err", "msg": "boom"}) == "err:boom"
