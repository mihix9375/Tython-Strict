//! Regression tests for #300 (`Enum`, `Flag`, `NamedTuple`, `NewType`).

use crate::common::{assert_ok_run, codes, has_err, TestProject};

#[test]
fn issue_300_invalid_definitions_rejected()
{
    let nt_order = "from typing import NamedTuple\nclass P(NamedTuple):\n    x: int = 0\n    y: int\n";
    assert!(has_err(nt_order, "TY204"), "{:?}", codes(nt_order));

    let nt_under = "from typing import NamedTuple\nclass P(NamedTuple):\n    _x: int\n";
    assert!(has_err(nt_under, "TY204"), "{:?}", codes(nt_under));

    let nt_rep = "from typing import NamedTuple\nclass P(NamedTuple):\n    x: int\nprint(P(1)._replace(nope=2))\n";
    assert!(has_err(nt_rep, "TY204"), "{:?}", codes(nt_rep));

    let dup_mem = "from enum import Enum\nclass C(Enum):\n    A = 1\n    A = 2\n";
    assert!(has_err(dup_mem, "TY204"), "{:?}", codes(dup_mem));

    let dup_uniq = "from enum import Enum, unique\n@unique\nclass C(Enum):\n    A = 1\n    B = 1\n";
    assert!(has_err(dup_uniq, "TY204"), "{:?}", codes(dup_uniq));

    let nt_is = "from typing import NewType\nA = NewType('A', int)\nprint(isinstance(1, A))\n";
    assert!(has_err(nt_is, "TY204"), "{:?}", codes(nt_is));
}

#[test]
fn issue_300_flag_match_mixin_exprs_ops_and_custom_init()
{
    let flag_non_exh = concat!(
        "from enum import Flag\nclass P(Flag):\n    R = 1\n    W = 2\n",
        "def f(p: P) -> int:\n    match p:\n        case P.R:\n            return 1\n        case P.W:\n            return 2\n",
    );
    assert!(has_err(flag_non_exh, "TY210"), "{:?}", codes(flag_non_exh));

    let mixin_and_ops = concat!(
        "from enum import Enum, Flag\n",
        "class S(str, Enum):\n    A = 'a'\n",
        "class P(Flag):\n    R = 1\n    W = 2\n    RW = R | W\n",
        "class C(Enum):\n    A = 1\n",
        "const p = P.R | P.W\n",
        "print(S.A.upper(), P.RW.value, len(C), C.A in C, list(C.__members__), P.R in p, [m.value for m in p], len(p))\n",
    );
    assert_ok_run("i300_ops", mixin_and_ops, &["A 3 1 True ['A'] True [1, 2] 2"]);

    let custom_init = concat!(
        "from enum import Enum\n",
        "class P(Enum):\n    mass: float\n    EARTH = 5.9\n",
        "    def __init__(self, m: float) -> None:\n        self.mass = m\n",
        "print(P.EARTH.mass)\n",
    );
    assert_ok_run("i300_init", custom_init, &["5.9"]);
}

#[test]
fn issue_300_cross_file_qualified_enum_match_exhaustive()
{
    let proj = TestProject::new("i300_xmod");
    proj.file("k.typy", "from enum import Enum\nclass C(Enum):\n    A = 1\n    B = 2\n");
    let res = proj.check_src(
        "main.typy",
        "import k\ndef f(c: k.C) -> int:\n    match c:\n        case k.C.A:\n            return 1\n        case k.C.B:\n            return 2\nprint(f(k.C.B))\n",
    );
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
}
