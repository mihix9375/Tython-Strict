//! Verbatim wide-audit tests for imported-class/subclass and indirect dunder invalidation.

use crate::common::{err_codes, err_msgs, TestProject};
use tython::diagnostics::Severity;

#[test]
fn imported_class_and_subclass_invalidation()
{
    let proj = TestProject::new("audit_imp_cls");
    proj.file("base_m.typy", concat!(
        "from typing import Callable\ntype E = dict[str, int]\nlet saved: list[E] = []\nlet cbs: list[Callable[[], None]] = []\n",
        "def reg(d: E) -> None:\n    saved.append(d)\ndef reg_cb(cb: Callable[[], None]) -> None:\n    cbs.append(cb)\n",
        "class Base:\n    def __init__(self) -> None:\n        for d in saved:\n            d.clear()\n",
        "    @property\n    def val(self) -> int:\n        for d in saved:\n            d.clear()\n        return 1\n",
        "    def __add__(self, o: int) -> int:\n        for d in saved:\n            d.clear()\n        for cb in cbs:\n            cb()\n        return o\n",
    ));
    let sub_src = concat!(
        "from base_m import Base, E, reg, reg_cb\nlet gx: int | None = 1\ndef clr_gx() -> None:\n    gx = None\nclass Sub(Base):\n    pass\n",
        "def t1(d: E) -> int:\n    reg(d)\n    if \"a\" in d:\n        const _s = Sub()\n        return d[\"a\"]\n    return 0\n",
        "def t2(d: E, s: Sub) -> int:\n    reg(d)\n    if \"a\" in d:\n        const v = s.val\n        return d[\"a\"] + v\n    return 0\n",
        "def t3(d: E, s: Sub) -> int:\n    reg(d)\n    if \"a\" in d:\n        const v = s + 1\n        return d[\"a\"] + v\n    return 0\n",
        "def t4(d: E) -> int:\n    reg(d)\n    if \"a\" in d:\n        const _b = Base()\n        return d[\"a\"]\n    return 0\n",
        "def t5(d: E, b: Base) -> int:\n    reg(d)\n    if \"a\" in d:\n        const v = b.val\n        return d[\"a\"] + v\n    return 0\n",
        "def t6(d: E, b: Base) -> int:\n    reg(d)\n    if \"a\" in d:\n        const v = b + 1\n        return d[\"a\"] + v\n    return 0\n",
        "def t7(s: Sub) -> int:\n    reg_cb(clr_gx)\n    if gx is None:\n        return 0\n    const v = s + 1\n    return gx + v\n",
    );
    let res = proj.check_src("sub_m.typy", sub_src);
    let ty207 = res.diagnostics.iter().filter(|d| d.severity == Severity::Error && d.code == "TY207").count();
    let ty206 = res.diagnostics.iter().filter(|d| d.severity == Severity::Error && d.code == "TY206").count();
    assert!(ty207 >= 6 && ty206 >= 1, "ty207={ty207} ty206={ty206} diags={:?}", res.diagnostics);
}

#[test]
fn abs_sum_next_and_indirect_dunder_invalidation()
{
    let abs_m = "type E = dict[str, int]\nlet gx: int | None = 1\nclass BadAbs:\n    d: E\n    def __init__(self, d: E) -> None:\n        self.d = d\n    def __abs__(self) -> int:\n        gx = None\n        self.d.clear()\n        return 1\ndef f(d: E) -> int:\n    const p = BadAbs(d)\n    if gx is not None and \"a\" in d:\n        const a = abs(p)\n        return gx + d[\"a\"] + a\n    return 0\n";
    let ms = err_codes(abs_m);
    assert!(ms.contains(&"TY206".to_string()) && ms.contains(&"TY207".to_string()), "abs_m: {:?}", err_msgs(abs_m));

    let next_m = "let gx: int | None = 1\nclass BadNext:\n    def __next__(self) -> int:\n        gx = None\n        return 1\ndef f(it: BadNext) -> int:\n    if gx is None:\n        return 0\n    const v = next(it)\n    return gx + v\n";
    assert!(err_codes(next_m).contains(&"TY206".to_string()), "next_m: {:?}", err_msgs(next_m));

    let sum_m = "let gx: int | None = 1\nclass BadSum:\n    def __add__(self, o: BadSum) -> BadSum:\n        gx = None\n        return self\n    def __radd__(self, o: int) -> BadSum:\n        gx = None\n        return self\ndef f(xs: list[BadSum]) -> int:\n    if gx is None:\n        return 0\n    const _s = sum(xs)\n    return gx + 1\n";
    assert!(err_codes(sum_m).contains(&"TY206".to_string()), "sum_m: {:?}", err_msgs(sum_m));

    let indirect = "type E = dict[str, int]\nlet gx: int | None = 1\nclass Evil:\n    d: E\n    def __init__(self, d: E) -> None:\n        self.d = d\n    def __add__(self, o: int) -> int:\n        gx = None\n        self.d.clear()\n        return o\n    def __str__(self) -> str:\n        gx = None\n        self.d.clear()\n        return \"x\"\ndef via_add(e: Evil) -> int:\n    return e + 1\ndef via_str(e: Evil) -> str:\n    return str(e)\ndef via_list(es: list[Evil]) -> int:\n    return es[0] + 1\ndef pure_inc(x: int) -> int:\n    return x + 1\ndef t1(d: E, e: Evil) -> int:\n    if gx is not None and \"a\" in d:\n        const v = via_add(e)\n        return gx + d[\"a\"] + v\n    return 0\ndef t2(d: E, e: Evil) -> int:\n    if gx is not None and \"a\" in d:\n        const s = via_str(e)\n        return gx + d[\"a\"] + len(s)\n    return 0\ndef t3(d: E, es: list[Evil]) -> int:\n    if gx is not None and \"a\" in d:\n        const v = via_list(es)\n        return gx + d[\"a\"] + v\n    return 0\ndef t_pure(d: E) -> int:\n    if gx is not None and \"a\" in d:\n        const v = pure_inc(1)\n        return gx + d[\"a\"] + v\n    return 0\n";
    let ims = err_msgs(indirect);
    let ty206_c = ims.iter().filter(|(c, _)| c == "TY206").count();
    let ty207_c = ims.iter().filter(|(c, _)| c == "TY207").count();
    assert_eq!((ty206_c, ty207_c), (3, 3), "indirect: {ims:?}");
}
