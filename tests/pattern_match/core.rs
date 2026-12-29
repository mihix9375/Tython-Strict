//! Core match/case exhaustiveness and regression tests (#82, #109, #111, #144, #204, #208, #223, #249).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, codes_named, err_codes};
use tython::analysis::checker::check_source;
use tython::codegen::emit_python;

#[test]
fn test_tagged_union_exhaustiveness_and_binding()
{
    let base = concat!(
        "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int, \"note\"?: str}\n",
        "type Err = {\"kind\": Literal[\"err\"], \"msg\": str}\n",
        "type Result = Ok | Err\n",
    );
    let good = format!(
        "{base}def render(r: Result) -> str:\n    match r:\n        \
         case {{\"kind\": \"ok\", \"value\": v, \"note\": _}}:\n            \
         const n: str = r[\"note\"]\n            return f\"{{v}}:{{n}}\"\n        \
         case {{\"kind\": \"ok\", \"value\": v}}:\n            return str(v)\n        \
         case {{\"kind\": \"err\", \"msg\": m}}:\n            return m\n"
    );
    let res_ok = check_source(&good, "ok_match.typy");
    assert!(res_ok.diagnostics.is_empty(), "{:?}", res_ok.diagnostics);
    assert!(!res_ok.exhausted_matches.is_empty());

    let missing_err = format!(
        "{base}def render(r: Result) -> str:\n    match r:\n        \
         case {{\"kind\": \"ok\", \"value\": v}}:\n            return str(v)\n    return \"fallback\"\n"
    );
    let res = check_source(&missing_err, "miss.typy");
    assert_eq!(res.diagnostics.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["TY210"]);
    assert!(res.diagnostics[0].message.contains("Err"));
}

#[test]
fn test_bool_literal_optional_class_guarded_and_seq_match()
{
    assert!(codes_named("def label(b: bool) -> str:\n    match b:\n        case True:\n            return \"yes\"\n        case False:\n            return \"no\"\n", "b.typy").is_empty());
    assert_eq!(codes_named("def label(b: bool) -> str:\n    match b:\n        case True:\n            return \"yes\"\n    return \"no\"\n", "bm.typy"), vec!["TY210"]);
    assert!(codes_named("type Dir = Literal[\"n\"] | Literal[\"s\"] | Literal[\"e\"]\ndef step(d: Dir) -> int:\n    match d:\n        case \"n\" | \"s\":\n            return 1\n        case \"e\":\n            return 2\n", "lit.typy").is_empty());

    let cls_ok = concat!(
        "class Box:\n    val: int\n    def __init__(self, v: int):\n        self.val = v\n",
        "def inspect_val(x: int | str | Box | None) -> int:\n    match x:\n",
        "        case None:\n            return 0\n",
        "        case int() as n:\n            return n + 1\n",
        "        case str():\n            return len(x)\n",
        "        case Box(val=v):\n            return v\n",
    );
    assert!(codes_named(cls_ok, "cls.typy").is_empty());
    assert_eq!(codes_named("def f(b: bool, flag: bool) -> int:\n    match b:\n        case True if flag:\n            return 1\n        case False:\n            return 0\n    return -1\n", "g.typy"), vec!["TY210"]);
    assert_eq!(codes_named("def f(b: bool) -> int:\n    match b:\n        case True:\n            const x = 1\n        case False:\n            return 0\n", "nr.typy"), vec!["TY208"]);
    assert!(codes_named("def pair_sum(p: tuple[int, int]) -> int:\n    match p:\n        case [a, b]:\n            return a + b\n", "seq.typy").is_empty());
}

#[test]
fn test_discriminated_union_literal_argument()
{
    let src = concat!(
        "type Ok = {'kind': Literal['ok'], 'value': int}\n",
        "type Err = {'kind': Literal['err'], 'msg': str}\n",
        "type Result = Ok | Err\n",
        "def handle(r: Result) -> str:\n    match r:\n",
        "        case {'kind': 'ok', 'value': v}:\n            return str(v)\n",
        "        case {'kind': 'err', 'msg': m}:\n            return m\n",
        "const a = handle({'kind': 'ok', 'value': 99})\n",
        "const b: Result = {'kind': 'err', 'msg': 'fail'}\n",
    );
    assert!(codes_named(src, "union_lit.typy").is_empty());
    let bad = format!("{src}const c = handle({{'kind': 'ok', 'value': 'wrong'}})\n");
    assert_eq!(codes_named(&bad, "union_lit_bad.typy"), vec!["TY204"]);
}

#[test]
fn test_issue_82_109_111_144_204_208_match_patterns()
{
    let no_ma = "class P:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\nmatch P(1):\n    case P(v):\n        print(v)\n";
    assert!(codes(no_ma).contains(&"TY204".to_string()));

    let m109 = "def f(x: unknown) -> str:\n    match x:\n        case int():\n            return \"int\"\n        case bool():\n            return \"bool\"\n        case _:\n            return \"other\"\nprint(f(True), f(1))\n";
    assert_ok_run("iss109", m109, &["bool int"]);
    assert!(codes("type P = {\"x\": int}\nconst v: unknown = 1\nmatch v:\n    case P():\n        pass\n").contains(&"TY204".to_string()));

    let m144 = "def f(x: unknown) -> int:\n    match x:\n        case int(y):\n            return y\n        case _:\n            return 0\nprint(f(True), f(7))\n";
    assert_ok_run("iss144", m144, &["0 7"]);

    let s204 = "from typing import Literal\ndef g(x: Literal[b\"a\", b\"b\"]) -> str:\n    match x:\n        case b\"a\":\n            return \"a\"\n        case b\"b\":\n            return \"b\"\nprint(g(b\"a\"))\n";
    assert_ok_run("iss204", s204, &["a"]);
    assert_ok_run_no_ruff("iss208_seq", "def f(x: tuple[object]) -> int:\n    match x:\n        case (int(a),):\n            return a\n        case _:\n            return 0\nprint(f((True,)))\n", &["0"]);
    assert_ok_run_no_ruff("iss208_map", "def f(x: dict[str, object]) -> int:\n    match x:\n        case {\"k\": int(a)}:\n            return a\n        case _:\n            return 0\nprint(f({\"k\": True}))\n", &["0"]);
}

#[test]
fn issue_223_249_or_patterns()
{
    let c1 = "def f(x: object) -> str:\n    match x:\n        case (int() | str()) as v:\n            return f\"v={v!r}\"\n        case _:\n            return \"other\"\n";
    assert!(err_codes(c1).is_empty());
    assert!(emit_python(&check_source(c1, "repro.typy"), false).contains("not isinstance(v, bool)"));

    let c2 = "def f(x: object) -> str:\n    match x:\n        case [int(a)] | [str(a)]:\n            return f\"a={a!r}\"\n        case _:\n            return \"other\"\n";
    assert!(err_codes(c2).is_empty());
    assert!(emit_python(&check_source(c2, "repro.typy"), false).contains("not isinstance(a, bool)"));

    let s249 = "def f(x: object) -> int:\n    match x:\n        case int(a) | None:\n            return 5\n        case _:\n            return 0\nprint(f(1))\n";
    assert!(err_codes(s249).contains(&"TY001".to_string()));
}
