//! Invariant Matrix #4a: single-pass `match_or`, bool-vs-int exclusion, and guard/class/mapping/sequence checks.

use crate::common::{assert_ok_run, codes, err_codes, has_err};
use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

#[test]
fn matrix_match_or_single_diagnostic_no_double_analysis()
{
    // An invalid sub-pattern inside an or-pattern must be analyzed once (no duplicate diagnostics).
    let src = concat!(
        "type T = {\"x\": int}\n",
        "def f(v: object) -> int:\n",
        "    match v:\n",
        "        case T() | str():\n",
        "            return 1\n",
        "        case _:\n",
        "            return 0\n",
    );
    let errs: Vec<_> = check_source(src, "or_single.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errs.len(), 1, "expected exactly 1 diagnostic from single-pass match_or, got {errs:?}");
    assert_eq!(errs[0].code, "TY204");

    // Multi-diagnostic class pattern inside match_or must not duplicate any (line, col, code, message).
    let cls_src = concat!(
        "class P:\n    x: int\n    def __init__(self, x: int) -> None:\n        self.x = x\n",
        "def f(v: object) -> int:\n",
        "    match v:\n",
        "        case P(1) | str():\n",
        "            return 1\n",
        "        case _:\n",
        "            return 0\n",
    );
    let cls_errs: Vec<_> = check_source(cls_src, "or_cls.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.line, d.col, d.code, d.message))
        .collect();
    let uniq: std::collections::BTreeSet<_> = cls_errs.iter().cloned().collect();
    assert_eq!(cls_errs.len(), uniq.len(), "duplicate diagnostics in match_or: {cls_errs:?}");
}

#[test]
fn matrix_match_or_exhaustiveness_and_bool_exclusion()
{
    let src = concat!(
        "def f(x: int | bool | str) -> str:\n",
        "    match x:\n",
        "        case int() | str():\n",
        "            return \"is\"\n",
        "        case True:\n",
        "            return \"t\"\n",
        "        case False:\n",
        "            return \"f\"\n",
    );
    assert!(err_codes(src).is_empty(), "{:?}", err_codes(src));
    assert_ok_run("mat_or_bool", &format!("{src}print(f(1), f(True), f(False), f(\"a\"))\n"), &["is t f is"]);

    let miss_bool = concat!(
        "def f(x: int | bool) -> str:\n",
        "    match x:\n",
        "        case int():\n",
        "            return \"i\"\n",
        "    return \"other\"\n",
    );
    assert_eq!(codes(miss_bool), vec!["TY210"]);
}

#[test]
fn matrix_match_guard_class_mapping_sequence()
{
    // Guarded arm must not mark union member exhausted.
    let guarded = "def f(x: int | str) -> int:\n    match x:\n        case int() if x > 0:\n            return x\n        case str():\n            return len(x)\n    return 0\n";
    assert_eq!(codes(guarded), vec!["TY210"]);

    // Guard accessing unknown attribute triggers TY205.
    let guard_unk = "def f(x: unknown) -> int:\n    match x:\n        case _ if x.ok:\n            return 1\n        case _:\n            return 0\n";
    assert!(has_err(guard_unk, "TY205"));

    // Mapping pattern narrows dict key presence; sequence pattern binds elements.
    let map_seq = concat!(
        "def f(d: dict[str, int]) -> int:\n",
        "    match d:\n",
        "        case {\"k\": v}:\n",
        "            return v + d[\"k\"]\n",
        "        case _:\n",
        "            return 0\n",
        "def g(p: tuple[int, str]) -> str:\n",
        "    match p:\n",
        "        case [n, s]:\n",
        "            return f\"{s}:{n}\"\n",
        "print(f({\"k\": 3}), g((2, \"hi\")))\n",
    );
    assert_ok_run("mat_map_seq", map_seq, &["6 hi:2"]);
}

#[test]
fn matrix_match_guard_fallthrough_side_effects()
{
    let dict_guard = concat!(
        "def f(d: dict[str, int]) -> int:\n",
        "    if \"a\" in d:\n",
        "        match 1:\n",
        "            case 1 if d.pop(\"a\", 0) > 10:\n",
        "                return 1\n",
        "            case _:\n",
        "                return d[\"a\"]\n",
        "    return 0\n",
    );
    assert!(has_err(dict_guard, "TY207"), "{:?}", err_codes(dict_guard));

    let global_guard = concat!(
        "let gx: int | None = 1\n",
        "def clear_false() -> bool:\n",
        "    gx = None\n",
        "    return False\n",
        "def f() -> int:\n",
        "    if gx is None:\n",
        "        return 0\n",
        "    match 1:\n",
        "        case 1 if clear_false():\n",
        "            return 1\n",
        "        case _:\n",
        "            return gx + 1\n",
    );
    assert!(has_err(global_guard, "TY206"), "{:?}", err_codes(global_guard));

    let pure_guard = concat!(
        "let gx: int | None = 1\n",
        "def is_big(n: int) -> bool:\n",
        "    return n > 10\n",
        "def f(d: dict[str, int]) -> int:\n",
        "    if gx is None or \"a\" not in d:\n",
        "        return 0\n",
        "    match gx:\n",
        "        case int() if is_big(gx):\n",
        "            return 1\n",
        "        case _:\n",
        "            return gx + d[\"a\"]\n",
    );
    assert!(err_codes(pure_guard).is_empty(), "{:?}", err_codes(pure_guard));
}
