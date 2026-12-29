//! Invariant Matrix #2: `check_with_default`, bidirectional expected propagation, single-eval calls, `set` methods, `__setitem__`, and `__iadd__`.

use crate::common::{assert_ok_run_no_ruff, err_codes, has_err, no_err};
use tython::analysis::checker::check_source;
use tython::diagnostics::Severity;

#[test]
fn matrix_check_with_default_across_all_apis()
{
    let src = concat!(
        "from collections.abc import Mapping\n",
        "type Cfg = {\"host\": str, \"port\"?: int}\n",
        "def f_dict_get(d: dict[str, list[int]]) -> list[int]:\n    return d.get(\"a\", [])\n",
        "def f_dict_pop(d: dict[str, list[int]]) -> list[int]:\n    return d.pop(\"a\", [])\n",
        "def f_map_get(m: Mapping[str, list[int]]) -> list[int]:\n    return m.get(\"a\", [])\n",
        "def f_td_get(c: Cfg) -> int | None:\n    return c.get(\"port\", None)\n",
        "def f_next(it: list[list[int]]) -> list[int]:\n    return next(iter(it), [])\n",
        "def f_min(xs: list[list[int]]) -> list[int]:\n    return min(xs, default=[])\n",
        "def f_max(xs: list[list[int]]) -> list[int]:\n    return max(xs, default=[])\n",
        "print(f_dict_get({}), f_dict_pop({}), f_map_get({}), f_td_get({\"host\": \"h\"}), f_next([]), f_min([]), f_max([]))\n",
    );
    assert_ok_run_no_ruff("mat_def", src, &["[] [] [] None [] [] []"]);
}

#[test]
fn matrix_expected_propagation_and_single_eval_iife()
{
    let src = concat!(
        "import asyncio\n",
        "from typing import Literal\n",
        "class Box[T]:\n    v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "async def get_list() -> list[int]:\n    return []\n",
        "async def f_await() -> list[int]:\n    return await get_list()\n",
        "const lc: list[Literal[1, 2]] = [1 for _ in [0]]\n",
        "const dc: dict[Literal[\"a\", \"b\"], list[int]] = {\"a\": [] for _ in [0]}\n",
        "const d_lit: dict[Literal[\"k\"], int] = {\"k\": 1}\n",
        "const bo: list[int] = [] or [1]\n",
        "const ec: list[int] = list()\n",
        "const bx: Box[int] | None = Box(3)\n",
        "const iife: int = (lambda x: x + 1)(4)\n",
        "print(asyncio.run(f_await()), lc, dc, d_lit, bo, ec, bx.v if bx is not None else 0, iife)\n",
    );
    assert_ok_run_no_ruff("mat_exp", src, &["[] [1] {'a': []} {'k': 1} [1] [] 3 5"]);

    // Single-eval lambda IIFE must emit exactly 1 diagnostic for an error inside the body.
    let bad_iife = "const x: int = (lambda n: n + \"bad\")(1)\n";
    let errs: Vec<_> = check_source(bad_iife, "iife.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errs.len(), 1, "expected 1 error from single-eval IIFE, got {errs:?}");
}

#[test]
fn matrix_single_eval_attribute_call()
{
    let src = concat!(
        "class Svc:\n",
        "    def take(self, n: int) -> int:\n        return n\n",
        "const s: Svc = Svc()\n",
        "const _ = s.take(\"oops\")\n",
    );
    let errs: Vec<_> = check_source(src, "attr_call.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errs.len(), 1, "expected single diagnostic on attribute call, got {errs:?}");
}

#[test]
fn matrix_set_methods_and_dunder_setitem_iadd()
{
    let set_src = concat!(
        "const a: set[int] = {1, 2}\n",
        "const b: set[int] = {2, 3}\n",
        "const sym: set[int] = a.symmetric_difference(b)\n",
        "const sub: bool = a.issubset(b)\n",
        "const sup: bool = a.issuperset(b)\n",
        "const dis: bool = a.isdisjoint(b)\n",
        "print(len(sym), sub, sup, dis)\n",
    );
    assert_ok_run_no_ruff("mat_set", set_src, &["2 False False False"]);
    assert!(has_err("const a: set[int] = {1}\nconst b = a.symmetric_difference({\"x\"})\n", "TY204"));

    let dunder_src = concat!(
        "class Bag:\n",
        "    data: dict[str, int]\n",
        "    def __init__(self) -> None:\n        self.data = {}\n",
        "    def __getitem__(self, k: str) -> int:\n        return self.data.get(k, 0)\n",
        "    def __setitem__(self, k: str, v: int) -> None:\n        self.data[k] = v\n",
        "class Acc:\n",
        "    v: int\n",
        "    def __init__(self, v: int) -> None:\n        self.v = v\n",
        "    def __iadd__(self, n: int) -> Acc:\n        self.v += n\n        return self\n",
        "const b: Bag = Bag()\nb[\"x\"] = 3\n",
        "let xs: list[Acc] = [Acc(1)]\nxs[0] += 4\n",
        "print(b[\"x\"], xs[0].v)\n",
    );
    assert_ok_run_no_ruff("mat_dunder_sub", dunder_src, &["3 5"]);
    assert!(no_err("class Bag:\n    def __setitem__(self, k: str, v: int) -> None:\n        pass\nconst b: Bag = Bag()\nb[\"k\"] = 1\n"));
    assert!(has_err("class Bag:\n    def __setitem__(self, k: str, v: int) -> None:\n        pass\nconst b: Bag = Bag()\nb[\"k\"] = \"bad\"\n", "TY204"), "{:?}", err_codes("class Bag:\n    def __setitem__(self, k: str, v: int) -> None:\n        pass\nconst b: Bag = Bag()\nb[\"k\"] = \"bad\"\n"));
}
