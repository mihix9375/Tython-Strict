//! Audit regression matrix: `with`/`async with` CM hook invalidation and local class shadowing.

use crate::common::{err_codes, has_err, no_err, TestProject};
use tython::diagnostics::Severity;

#[test]
fn matrix_with_local_class_enter_and_exit_invalidation()
{
    let enter_nl = concat!(
        "def outer(x: int | None) -> int:\n",
        "    if x is None:\n        return 0\n",
        "    class CM:\n",
        "        def __enter__(self) -> int:\n",
        "            nonlocal x\n",
        "            x = None\n",
        "            return 1\n",
        "        def __exit__(self, *a: object) -> None:\n",
        "            pass\n",
        "    with CM():\n",
        "        return x + 1\n",
    );
    assert!(has_err(enter_nl, "TY206"), "{:?}", err_codes(enter_nl));

    let exit_nl = concat!(
        "def outer(x: int | None) -> int:\n",
        "    if x is None:\n        return 0\n",
        "    class CM:\n",
        "        def __enter__(self) -> int:\n",
        "            return 1\n",
        "        def __exit__(self, *a: object) -> None:\n",
        "            nonlocal x\n",
        "            x = None\n",
        "    with CM():\n",
        "        pass\n",
        "    return x + 1\n",
    );
    assert!(has_err(exit_nl, "TY206"), "{:?}", err_codes(exit_nl));
}

#[test]
fn matrix_with_imported_cm_and_pure_stdlib_cm()
{
    let proj = TestProject::new("mat_with_imp");
    proj.file("cms.typy", concat!(
        "from typing import Callable\n",
        "type E = dict[str, int]\n",
        "let saved: list[E] = []\n",
        "let cbs: list[Callable[[], None]] = []\n",
        "def reg(d: E) -> None:\n    saved.append(d)\n",
        "def reg_cb(cb: Callable[[], None]) -> None:\n    cbs.append(cb)\n",
        "class EvilEnter:\n",
        "    def __enter__(self) -> int:\n",
        "        for d in saved:\n            d.clear()\n",
        "        for cb in cbs:\n            cb()\n",
        "        return 1\n",
        "    def __exit__(self, *a: object) -> None:\n        pass\n",
        "class EvilExit:\n",
        "    def __enter__(self) -> int:\n        return 1\n",
        "    def __exit__(self, *a: object) -> None:\n",
        "        for d in saved:\n            d.clear()\n",
        "        for cb in cbs:\n            cb()\n",
    ));
    let res = proj.check_src("app.typy", concat!(
        "from cms import EvilEnter, EvilExit, E, reg, reg_cb\n",
        "let gx: int | None = 1\n",
        "def clr() -> None:\n    gx = None\n",
        "def t_enter(d: E) -> int:\n",
        "    reg(d)\n    reg_cb(clr)\n",
        "    if gx is None or \"a\" not in d:\n        return 0\n",
        "    with EvilEnter():\n",
        "        return gx + d[\"a\"]\n",
        "def t_exit(d: E) -> int:\n",
        "    reg(d)\n    reg_cb(clr)\n",
        "    if gx is None or \"a\" not in d:\n        return 0\n",
        "    with EvilExit():\n",
        "        pass\n",
        "    return gx + d[\"a\"]\n",
    ));
    let ty206 = res.diagnostics.iter().filter(|d| d.severity == Severity::Error && d.code == "TY206").count();
    let ty207 = res.diagnostics.iter().filter(|d| d.severity == Severity::Error && d.code == "TY207").count();
    assert_eq!((ty206, ty207), (2, 2), "{:?}", res.diagnostics);

    let pure_cm = concat!(
        "import io, threading\n",
        "let gx: int | None = 1\n",
        "def clr() -> None:\n    gx = None\n",
        "def f(d: dict[str, int]) -> int:\n",
        "    const buf = io.StringIO()\n",
        "    const lk = threading.Lock()\n",
        "    if gx is None or \"a\" not in d:\n        return 0\n",
        "    with buf:\n        pass\n",
        "    with lk:\n        return gx + d[\"a\"]\n",
    );
    assert!(no_err(pure_cm), "{:?}", err_codes(pure_cm));
}

#[test]
fn matrix_local_class_shadowing_top_level_class()
{
    let src = concat!(
        "class P:\n    pass\n",
        "def f(d: dict[str, int]) -> int:\n",
        "    if \"a\" not in d:\n        return 0\n",
        "    class P:\n",
        "        @property\n",
        "        def v(self) -> int:\n",
        "            return d.pop(\"a\", 0)\n",
        "    const _n = P().v\n",
        "    return d[\"a\"] + _n\n",
    );
    assert!(has_err(src, "TY207"), "{:?}", err_codes(src));
}
