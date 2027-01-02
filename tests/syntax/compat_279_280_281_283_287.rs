//! Regression tests for #279, #280, #281, #283, and #287 (syntax and core compatibility).

use std::process::Command;

use crate::common::{assert_ok_run, codes, find_python, has_err};
use tython::analysis::checker::check_source;
use tython::codegen::emit_python;

#[test]
fn issue_279_quoted_type_annotations_and_literal_safety()
{
    let src = concat!(
        "from typing import Literal\n",
        "class User:\n    def me(self) -> \"User\":\n        return self\n",
        "def f(u: \"User\", us: list[\"User\"], x: \"int | None\", k: Literal[\"a\"]) -> int:\n",
        "    return (0 if x is None else x) + len(us) + len(k)\n",
        "print(f(User().me(), [User()], 3, \"a\"))\n",
    );
    assert_ok_run("i279_qt", src, &["5"]);

    let bad_lit = concat!(
        "from typing import Literal\n",
        "def f(k: Literal[\"a\"]) -> str:\n    return k\nprint(f(\"b\"))\n",
    );
    assert!(has_err(bad_lit, "TY204"), "{:?}", codes(bad_lit));
}

#[test]
fn issue_280_self_annotated_fields_in_init()
{
    let src = concat!(
        "class Queue:\n    def __init__(self) -> None:\n        self.items: list[int] = []\n",
        "const q = Queue()\nq.items.append(1)\nprint(q.items)\n",
    );
    assert_ok_run("i280_self_ann", src, &["[1]"]);

    let bad = concat!(
        "class Queue:\n    def __init__(self) -> None:\n        self.items: list[int] = []\n",
        "const q = Queue()\nq.items.append(\"x\")\n",
    );
    assert!(has_err(bad, "TY204"), "{:?}", codes(bad));
}

#[test]
fn issue_281_multi_dim_slices_slice_type_and_list_slice_assign()
{
    let src = concat!(
        "class Grid:\n",
        "    def __getitem__(self, k: object) -> str:\n        return str(k)\n",
        "    def __setitem__(self, k: object, v: int) -> None:\n        print(k, v)\n",
        "class Row:\n    def __getitem__(self, k: slice) -> str:\n        return str(k)\n",
        "print(Grid()[1, 2:3])\nprint(Grid()[:, 0])\n",
        "const g = Grid()\ng[0:2, 1] = 5\n",
        "print(Row()[1:2])\n",
        "let xs: list[int] = [1, 2, 3]\nxs[0:1] = [8, 9]\nprint(xs)\n",
    );
    assert_ok_run("i281_slice", src, &["(1, slice(2, 3, None))", "(slice(None, None, None), 0)", "5", "slice(1, 2, None)", "[8, 9, 2, 3]"]);

    let bad_assign = "let xs: list[int] = [1, 2]\nxs[0:1] = [\"a\"]\n";
    assert!(has_err(bad_assign, "TY204"), "{:?}", codes(bad_assign));
}

#[test]
fn issue_283_destructuring_const_and_let_declarations()
{
    let src = concat!(
        "def pair() -> tuple[int, str]:\n    return 1, \"x\"\n",
        "const a, b = 1, \"x\"\nlet (c, d) = pair()\n",
        "const h, *rest = [1, 2, 3]\nconst (p, q), r = (1, 2), 3\n",
        "print(a, b, c, d, h, rest, p, q, r)\n",
    );
    assert_ok_run("i283_unpack", src, &["1 x 1 x 1 [2, 3] 1 2 3"]);

    let bad_const = "const a, b = 1, \"x\"\na = 2\n";
    assert!(has_err(bad_const, "TY203"), "{:?}", codes(bad_const));
}

#[test]
fn issue_287_class_kwargs_nested_class_except_star_complex_and_xid_ident()
{
    let src = concat!(
        "from abc import ABCMeta\n",
        "class A(metaclass=ABCMeta):\n    pass\n",
        "class Outer:\n    class Inner:\n        public v: int = 1\n",
        "try:\n    raise ExceptionGroup(\"g\", [ValueError(\"x\")])\nexcept* ValueError:\n    print(\"caught_star\")\n",
        "print(Outer.Inner().v, 1.5j)\n",
    );
    assert_ok_run("i287_compat", src, &["caught_star", "1 1.5j"]);

    let xid_src = "def 赤・青() -> None:\n    print(\"xid_ok\")\n赤・青()\n";
    let res = check_source(xid_src, "i287_xid.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let emitted = emit_python(&res, true);
    assert!(emitted.contains("def 赤・青() -> None:"), "{emitted}");
    let (prog, pfx) = find_python();
    let ver = Command::new(&prog).args(&pfx).args(["-c", "import sys; print(int(sys.version_info >= (3, 13)))"]).output().expect("py ver");
    if String::from_utf8_lossy(&ver.stdout).trim() == "1"
    {
        let out = Command::new(&prog).args(&pfx).args(["-c", &emitted]).output().expect("run xid");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains("xid_ok"));
    }
}
