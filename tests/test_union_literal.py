"""Regression tests for passing dict literals to discriminated union parameters."""

from tython.checker import check_source


def test_discriminated_union_literal_argument() -> None:
    """Passing a dict literal directly to a tagged union TypedDictShape succeeds."""
    src = (
        "type Ok = {'kind': Literal['ok'], 'value': int}\n"
        "type Err = {'kind': Literal['err'], 'msg': str}\n"
        "type Result = Ok | Err\n"
        "def handle(r: Result) -> str:\n"
        "    match r:\n"
        "        case {'kind': 'ok', 'value': v}:\n"
        "            return str(v)\n"
        "        case {'kind': 'err', 'msg': m}:\n"
        "            return m\n"
        "const a = handle({'kind': 'ok', 'value': 99})\n"
        "const b: Result = {'kind': 'err', 'msg': 'fail'}\n"
    )
    res = check_source(src, "union_lit.typy")
    assert res.diagnostics == ()

    bad = src + "const c = handle({'kind': 'ok', 'value': 'wrong'})\n"
    bad_res = check_source(bad, "union_lit_bad.typy")
    assert [d.code for d in bad_res.diagnostics] == ["TY204"]
