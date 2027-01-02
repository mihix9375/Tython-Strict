//! Regression tests for #276 (union attribute, aug-assign, property, del, and subscript writes).

use crate::common::{assert_ok_run, codes, has_err};

#[test]
fn issue_276_union_attr_writes_reject_mismatch_and_allow_common()
{
    let int_vs_str = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: str = \"a\"\n",
        "def f(x: A | B) -> None:\n    x.v = 5\n",
    );
    assert!(has_err(int_vs_str, "TY204"), "{:?}", codes(int_vs_str));

    let int_vs_opt = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: int | None = 1\n",
        "def f(x: A | B) -> None:\n    x.v = None\n",
    );
    assert!(has_err(int_vs_opt, "TY204"), "{:?}", codes(int_vs_opt));

    let int_vs_float = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: float = 1.0\n",
        "def f(x: A | B) -> None:\n    x.v = 1.5\n",
    );
    assert!(has_err(int_vs_float, "TY204"), "{:?}", codes(int_vs_float));

    let same_int = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: int = 2\n",
        "def f(x: A | B) -> int:\n    x.v = 5\n    return x.v\n",
        "print(f(A()), f(B()))\n",
    );
    assert_ok_run("i276_same", same_int, &["5 5"]);
}

#[test]
fn issue_276_union_aug_property_del_and_subscript_writes()
{
    let aug_bad = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: str = \"a\"\n",
        "def f(x: A | B) -> None:\n    x.v += 1\n",
    );
    assert!(has_err(aug_bad, "TY204"), "{:?}", codes(aug_bad));

    let aug_ok = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    public v: int = 2\n",
        "def f(x: A | B) -> int:\n    x.v += 3\n    return x.v\n",
        "print(f(A()), f(B()))\n",
    );
    assert_ok_run("i276_aug", aug_ok, &["4 5"]);

    let prop_bad = concat!(
        "class A:\n    private _v: int = 1\n",
        "    @property\n    def v(self) -> int:\n        return self._v\n",
        "    @v.setter\n    def v(self, n: int) -> None:\n        self._v = n\n",
        "class B:\n    private _v: int = 1\n",
        "    @property\n    def v(self) -> int:\n        return self._v\n",
        "def f(x: A | B) -> None:\n    x.v = 2\n",
    );
    assert!(has_err(prop_bad, "TY204"), "{:?}", codes(prop_bad));

    let del_bad = concat!(
        "class A:\n    public v: int = 1\n",
        "class B:\n    pass\n",
        "def f(x: A | B) -> None:\n    del x.v\n",
    );
    assert!(has_err(del_bad, "TY204"), "{:?}", codes(del_bad));

    let sub_dict_bad = concat!(
        "def f(d: dict[str, int] | dict[str, str]) -> None:\n    d[\"k\"] = 1\n",
    );
    assert!(has_err(sub_dict_bad, "TY204"), "{:?}", codes(sub_dict_bad));

    let sub_list_bad = concat!(
        "def f(xs: list[int] | list[str]) -> None:\n    xs[0] = 1\n",
    );
    assert!(has_err(sub_list_bad, "TY204"), "{:?}", codes(sub_list_bad));

    let sub_list_ok = concat!(
        "class BoxList:\n    private _xs: list[int]\n",
        "    def __init__(self, xs: list[int]) -> None:\n        self._xs = xs\n",
        "    def __setitem__(self, i: int, v: int) -> None:\n        self._xs[i] = v\n",
        "    def first(self) -> int:\n        return self._xs[0]\n",
        "def f(xs: list[int] | BoxList) -> None:\n    xs[0] = 9\n",
        "let a: list[int] = [1, 2]\nconst b = BoxList([3, 4])\nf(a)\nf(b)\nprint(a[0], b.first())\n",
    );
    assert_ok_run("i276_sub_ok", sub_list_ok, &["9 9"]);

    let branch_sub = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n    class K:\n        public v: int = 1\n",
        "else:\n    class K:\n        public v: str = \"x\"\n",
        "class L(K):\n    pass\n",
        "const l = L()\nl.v = \"nope\"\n",
    );
    assert!(has_err(branch_sub, "TY204"), "{:?}", codes(branch_sub));
}
