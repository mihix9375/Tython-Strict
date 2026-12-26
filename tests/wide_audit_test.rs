//! Regression tests for the codebase-wide soundness and correctness audit.

mod common;

use common::{assert_ok_run_no_ruff, TempDir};
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "audit.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code.to_string())
        .collect()
}

fn err_msgs(src: &str) -> Vec<(String, String)>
{
    check_source(src, "audit.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code.to_string(), d.message))
        .collect()
}

#[test]
fn loop_break_preserves_mutations_and_del()
{
    let for_gl = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef f(xs: list[int]) -> int:\n    if gx is None:\n        return 0\n    for x in xs:\n        if x == 1:\n            clear()\n            break\n    return gx + 1\n";
    assert!(err_codes(for_gl).contains(&"TY206".to_string()), "for_gl: {:?}", err_msgs(for_gl));

    let for_dk = "def f(d: dict[str, int], xs: list[int]) -> int:\n    if \"a\" in d:\n        for x in xs:\n            if x == 1:\n                d.pop(\"a\")\n                break\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(for_dk).contains(&"TY207".to_string()), "for_dk: {:?}", err_msgs(for_dk));

    let while_gl = "let gx: int | None = 1\ndef clear() -> None:\n    gx = None\ndef f(n: int) -> int:\n    if gx is None:\n        return 0\n    while n > 0:\n        clear()\n        break\n    return gx + 1\n";
    assert!(err_codes(while_gl).contains(&"TY206".to_string()), "while_gl: {:?}", err_msgs(while_gl));

    let del_brk = "def f(xs: list[int]) -> int:\n    let i: int = 0\n    for i in xs:\n        if i == 1:\n            del i\n            break\n    return i\n";
    assert!(err_codes(del_brk).contains(&"TY202".to_string()), "del_brk: {:?}", err_msgs(del_brk));

    let pure_brk = "def f(x: int | None, xs: list[int]) -> int:\n    if x is None:\n        return 0\n    for v in xs:\n        if v == 1:\n            break\n    return x + 1\n";
    assert!(err_codes(pure_brk).is_empty(), "pure_brk: {:?}", err_msgs(pure_brk));

    let else_clean = "def f(xs: list[int]) -> int:\n    let y: int = 0\n    for v in xs:\n        if v == 1:\n            del y\n            break\n    else:\n        return y + 1\n    return 0\n";
    assert!(err_codes(else_clean).is_empty(), "else_clean: {:?}", err_msgs(else_clean));
}

#[test]
fn sequence_unpacking_iter_invalidation_and_types()
{
    let gen_inv = "let gx: int | None = 1\ndef clr() -> int:\n    gx = None\n    return 1\ndef f() -> int:\n    const g = (clr() for _ in [1, 2])\n    if gx is None:\n        return 0\n    let a: int = 0\n    let b: int = 0\n    a, b = g\n    return gx + a + b\n";
    assert!(err_codes(gen_inv).contains(&"TY206".to_string()), "gen_inv: {:?}", err_msgs(gen_inv));

    let custom_it = "from typing import Iterator\nlet gx: int | None = 1\nclass BadIt:\n    def __iter__(self) -> Iterator[int]:\n        gx = None\n        return iter([1, 2])\ndef f(it: BadIt) -> int:\n    if gx is None:\n        return 0\n    let a: int = 0\n    let b: int = 0\n    a, b = it\n    return gx + a + b\n";
    assert!(err_codes(custom_it).contains(&"TY206".to_string()), "custom_it: {:?}", err_msgs(custom_it));

    let bad_non_iter = "def f() -> int:\n    let a: object = 0\n    let b: object = 0\n    a, b = 42\n    return 0\n";
    assert!(err_codes(bad_non_iter).contains(&"TY204".to_string()), "bad_non_iter: {:?}", err_msgs(bad_non_iter));

    let bad_opt = "def f(t: tuple[int, int] | None) -> int:\n    let a: object = 0\n    let b: object = 0\n    a, b = t\n    return 0\n";
    assert!(err_codes(bad_opt).contains(&"TY206".to_string()), "bad_opt: {:?}", err_msgs(bad_opt));

    let union_tup = "def f(flag: bool) -> int:\n    const t = (1, \"x\") if flag else (2, None)\n    let a: int = 0\n    let b: str | None = None\n    a, b = t\n    return a + (len(b) if b is not None else 0)\n";
    assert!(err_codes(union_tup).is_empty(), "union_tup: {:?}", err_msgs(union_tup));
}

#[test]
fn imported_class_and_subclass_invalidation()
{
    let tmp = TempDir::new("audit_imp_cls");
    tmp.write("base_m.typy", concat!(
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
    let sub_p = tmp.write("sub_m.typy", sub_src);
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    let res = check_source_with_loader(sub_src, sub_p.to_str().unwrap(), &mut loader);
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

#[test]
fn interface_mutability_and_match_object_pattern()
{
    let ro = "interface HasX:\n    x: int\nclass ReadOnlyX:\n    @property\n    def x(self) -> int:\n        return 1\ndef m(h: HasX) -> None:\n    h.x = 2\nm(ReadOnlyX())\n";
    assert!(err_codes(ro).contains(&"TY204".to_string()), "ro: {:?}", err_msgs(ro));

    let sub_ro = "class Base:\n    x: int\n    def __init__(self) -> None:\n        self.x = 0\nclass Sub(Base):\n    @property\n    def x(self) -> int:\n        return 1\n";
    assert!(err_codes(sub_ro).contains(&"TY204".to_string()), "sub_ro: {:?}", err_msgs(sub_ro));

    let frz = "from dataclasses import dataclass\ninterface HasX:\n    x: int\n@dataclass(frozen=True)\nclass FrozenX:\n    x: int\ndef m(h: HasX) -> None:\n    h.x = 2\nm(FrozenX(1))\n";
    assert!(err_codes(frz).contains(&"TY204".to_string()), "frz: {:?}", err_msgs(frz));

    let rw = "interface HasX:\n    x: int\nclass ReadWriteX:\n    private _x: int\n    def __init__(self, x: int) -> None:\n        self._x = x\n    @property\n    def x(self) -> int:\n        return self._x\n    @x.setter\n    def x(self, v: int) -> None:\n        self._x = v\ndef m(h: HasX) -> int:\n    h.x = 5\n    return h.x\nprint(m(ReadWriteX(1)))\n";
    assert_ok_run_no_ruff("audit_iface_rw", rw, &["5"]);

    let match_ok = "def f(x: int | str) -> int:\n    match x:\n        case int():\n            return 1\n        case object():\n            return 2\nprint(f(1), f(\"a\"))\n";
    assert_ok_run_no_ruff("audit_match_obj", match_ok, &["1 2"]);

    let match_pos = "def f(x: int | str) -> int:\n    match x:\n        case object(y):\n            return 1\n    return 0\n";
    assert!(err_codes(match_pos).contains(&"TY204".to_string()), "match_pos: {:?}", err_msgs(match_pos));

    let match_kw = "def f(x: int | str) -> int:\n    match x:\n        case object(x=v):\n            return 1\n";
    assert!(err_codes(match_kw).contains(&"TY210".to_string()), "match_kw: {:?}", err_msgs(match_kw));
}
