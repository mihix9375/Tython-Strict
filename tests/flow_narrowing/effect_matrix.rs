//! Invariant Matrix #1: default-closed effect purity, implicit dunders, transitive closure/`__post_init__`, local-class `nonlocal`, `excluded_int`, and `"name:k"`.

use crate::common::{err_codes, has_err, no_err, TestProject};
use tython::diagnostics::Severity;

#[test]
fn matrix_default_closed_builtin_and_method_purity()
{
    // Typed external stub function with no AST body is Opaque -> invalidates narrowed global (when a writer exists) and dict key.
    let proj = TestProject::new("mat_opaque");
    proj.file("ext.pyi", "def mysterious() -> None: ...\n");
    let res = proj.check_src("main.typy", concat!(
        "from ext import mysterious\n",
        "let gx: int | None = 1\n",
        "def clear_gx() -> None:\n",
        "    gx = None\n",
        "def f(d: dict[str, int]) -> int:\n",
        "    if gx is None or \"a\" not in d:\n        return 0\n",
        "    mysterious()\n",
        "    return gx + d[\"a\"]\n",
    ));
    let codes: Vec<_> = res.diagnostics.iter().filter(|d| d.severity == Severity::Error).map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"TY206") && codes.contains(&"TY207"), "{codes:?}");

    // list.sort(key=...) is Opaque -> invalidates dict narrowing.
    let sort_kw = concat!(
        "def f(d: dict[str, int], xs: list[int]) -> int:\n",
        "    if \"a\" in d:\n",
        "        xs.sort(key=lambda _: d.pop(\"a\", 0))\n",
        "        return d[\"a\"]\n",
        "    return 0\n",
    );
    assert!(has_err(sort_kw, "TY207"), "{:?}", err_codes(sort_kw));

    // Pure str method preserves both global narrowing (even when clear_gx exists) and dict key narrowing.
    let pure_str = concat!(
        "let gx: int | None = 1\n",
        "def clear_gx() -> None:\n",
        "    gx = None\n",
        "def f(d: dict[str, int]) -> int:\n",
        "    if gx is None or \"a\" not in d:\n        return 0\n",
        "    const _s = \"hello\".upper()\n",
        "    return gx + d[\"a\"]\n",
    );
    assert!(no_err(pure_str), "{:?}", err_codes(pure_str));
}

#[test]
fn matrix_implicit_dunders_hash_eq_sort_join_int()
{
    let cases = [
        ("subscript_hash", "let g: int | None = 1\nclass C:\n    def __hash__(self) -> int:\n        g = None\n        return 1\ndef f(c: C, d: dict[C, int]) -> int:\n    if g is None:\n        return 0\n    if c in d:\n        return g + d[c]\n    return 0\n"),
        ("subscript_eq", "let g: int | None = 1\nclass C:\n    def __eq__(self, o: object) -> bool:\n        g = None\n        return True\n    def __hash__(self) -> int:\n        return 1\ndef f(c: C, d: dict[C, int]) -> int:\n    if g is None:\n        return 0\n    if c in d:\n        return g + d[c]\n    return 0\n"),
        ("list_sort_lt", "let g: int | None = 1\nclass C:\n    def __lt__(self, o: C) -> bool:\n        g = None\n        return False\ndef f(xs: list[C]) -> int:\n    if g is None:\n        return 0\n    xs.sort()\n    return g + 1\n"),
        ("str_join_gen", "let g: int | None = 1\ndef bad() -> str:\n    g = None\n    return \"x\"\ndef f() -> int:\n    if g is None:\n        return 0\n    const _s = \",\".join(bad() for _ in [1])\n    return g + 1\n"),
        ("int_ctor_dunder", "let g: int | None = 1\nclass C:\n    def __int__(self) -> int:\n        g = None\n        return 1\ndef f(c: C) -> int:\n    if g is None:\n        return 0\n    const _n = int(c)\n    return g + _n\n"),
    ];
    for (name, src) in cases
    {
        assert!(has_err(src, "TY206"), "{name}: {:?}", err_codes(src));
    }
}

#[test]
fn matrix_transitive_closure_and_post_init_invalidation()
{
    let post_init = concat!(
        "from dataclasses import dataclass\n",
        "let gx: int | None = 1\n",
        "@dataclass\nclass Trigger:\n",
        "    x: int\n",
        "    def __post_init__(self) -> None:\n",
        "        gx = None\n",
        "def make() -> Trigger:\n",
        "    return Trigger(1)\n",
        "def outer() -> int:\n",
        "    if gx is None:\n        return 0\n",
        "    const _t = make()\n",
        "    return gx + 1\n",
    );
    assert!(has_err(post_init, "TY206"), "{:?}", err_codes(post_init));

    let chain = concat!(
        "let gx: int | None = 1\n",
        "def leaf() -> None:\n    gx = None\n",
        "def mid() -> None:\n    leaf()\n",
        "def top() -> None:\n    mid()\n",
        "def outer() -> int:\n",
        "    if gx is None:\n        return 0\n",
        "    top()\n",
        "    return gx + 1\n",
    );
    assert!(has_err(chain, "TY206"), "{:?}", err_codes(chain));
}

#[test]
fn matrix_local_class_nonlocal_and_same_type_dict_invalidation()
{
    let local_prop = concat!(
        "def outer(x: int | None) -> int:\n",
        "    if x is None:\n        return 0\n",
        "    class Local:\n",
        "        @property\n",
        "        def v(self) -> int:\n",
        "            nonlocal x\n",
        "            x = None\n",
        "            return 1\n",
        "    const _n = Local().v\n",
        "    return x + _n\n",
    );
    assert!(has_err(local_prop, "TY206"), "{:?}", err_codes(local_prop));

    let local_dunder = concat!(
        "def outer(x: int | None) -> int:\n",
        "    if x is None:\n        return 0\n",
        "    class Local:\n",
        "        def __neg__(self) -> int:\n",
        "            nonlocal x\n",
        "            x = None\n",
        "            return 0\n",
        "    const _n = -Local()\n",
        "    return x + _n\n",
    );
    assert!(has_err(local_dunder, "TY206"), "{:?}", err_codes(local_dunder));

    // Mutating same-typed dict alias invalidates `"d:k"` while different value/key type preserves it.
    let same_t = "def f(d: dict[str, int], e: dict[str, int], k: str) -> int:\n    if k in d:\n        e.pop(k, 0)\n        return d[k]\n    return 0\n";
    assert!(has_err(same_t, "TY207"), "{:?}", err_codes(same_t));
    let diff_t = "def f(d: dict[str, int], e: dict[int, str], k: str) -> int:\n    if k in d:\n        e.pop(1, \"\")\n        return d[k]\n    return 0\n";
    assert!(no_err(diff_t), "{:?}", err_codes(diff_t));
}

#[test]
fn matrix_excluded_int_across_loops_comps_and_match()
{
    let loop_clears = concat!(
        "def f(v: int | float | str, xs: list[int]) -> str:\n",
        "    if isinstance(v, int):\n        return \"i\"\n",
        "    for _ in xs:\n        v = 1\n",
        "    if isinstance(v, float):\n        return \"f\"\n",
        "    return v.upper()\n",
    );
    assert!(!err_codes(loop_clears).is_empty(), "loop reassign must clear excluded_int");

    let comp_ok = concat!(
        "def f(v: int | float | str) -> str:\n",
        "    if isinstance(v, int):\n        return \"i\"\n",
        "    const _xs = [i for i in [1, 2]]\n",
        "    if isinstance(v, float):\n        return \"f\"\n",
        "    return v.upper()\n",
    );
    assert!(no_err(comp_ok), "{:?}", err_codes(comp_ok));

    let match_int = concat!(
        "def f(v: int | float | str) -> str:\n",
        "    match v:\n",
        "        case int():\n            return \"i\"\n",
        "        case float():\n            return \"f\"\n",
        "        case str():\n            return v.upper()\n",
    );
    assert!(no_err(match_int), "{:?}", err_codes(match_int));
}
