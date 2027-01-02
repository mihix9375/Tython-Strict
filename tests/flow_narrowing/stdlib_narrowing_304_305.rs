//! Regression tests for #304 (stdlib typing/async helpers) and #305 (narrowing & small checks).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, has_err};

#[test]
fn issue_304_star_import_cast_partial_gather_alias_typeguard_bytes()
{
    let star_ok = "from typing import *\nconst X = 1\nprint(X)\n";
    assert_ok_run("i304_star", star_ok, &["1"]);

    let src = concat!(
        "import asyncio\nfrom functools import partial, reduce\nfrom typing import TypeAlias, TypeGuard, TypeIs, cast\n",
        "Vec: TypeAlias = list[float]\n",
        "def g(x: object) -> int:\n    return cast(int, x)\n",
        "def add(a: int, b: int) -> int:\n    return a + b\n",
        "def is_str(x: int | str) -> TypeGuard[str]:\n    return isinstance(x, str)\n",
        "def is_int(x: int | str) -> TypeIs[int]:\n    return isinstance(x, int)\n",
        "def use_g(x: int | str) -> str:\n    if is_str(x):\n        return x + 'a'\n    return 'b'\n",
        "def use_i(x: int | str) -> str:\n    if is_int(x):\n        return str(x + 1)\n    return x\n",
        "def sum_v(v: Vec) -> float:\n    return sum(v)\n",
        "async def one() -> int:\n    return 1\n",
        "async def main() -> int:\n    const a, b = await asyncio.gather(one(), one())\n    const t = asyncio.create_task(one())\n    return a + b + await t\n",
        "print(g(1), partial(add, 1)(2), reduce(add, [1, 2, 3]), asyncio.run(main()), sum_v([1.5]), use_g('q'), use_i('z'), b'a'.upper(), b'A'.lower(), b'1'.isdigit())\n",
    );
    assert_ok_run_no_ruff("i304_all", src, &["1 3 6 3 1.5 qa z b'A' b'a' True"]);
}

#[test]
fn issue_305_walrus_fstring_del_union_subscript_and_narrowing()
{
    let walrus_and = "def f(a: bool) -> None:\n    if a and (n := 3) > 1:\n        pass\n    print(n)\n";
    assert!(has_err(walrus_and, "TY202"), "{:?}", codes(walrus_and));

    let walrus_ifexp = "def f(a: bool) -> None:\n    const v = (n := 3) if a else 0\n    print(v, n)\n";
    assert!(has_err(walrus_ifexp, "TY202"), "{:?}", codes(walrus_ifexp));

    let fstr = "const x = 1\nprint(f\"{x:{nope}}\")\n";
    assert!(has_err(fstr, "TY202"), "{:?}", codes(fstr));

    let del_missing = "class G:\n    def __getitem__(self, k: int) -> int:\n        return k\ndel G()[1]\n";
    assert!(has_err(del_missing, "TY204"), "{:?}", codes(del_missing));

    let del_slice = "class D:\n    def __delitem__(self, k: int) -> None:\n        pass\ndel D()[1:2]\n";
    assert!(has_err(del_slice, "TY204"), "{:?}", codes(del_slice));

    let ok = concat!(
        "from collections.abc import Callable\n",
        "def sub(v: list[int] | tuple[int, ...]) -> int:\n    return v[0]\n",
        "def by_type(v: int | str) -> int:\n    if type(v) is int:\n        return v + 1\n    return 0\n",
        "def by_in(v: int | str) -> int:\n    if v in (1, 2):\n        return v + 1\n    return 0\n",
        "def by_call(v: Callable[[], int] | int) -> int:\n    if callable(v):\n        return v()\n    return v\n",
        "print(sub([1]) + sub((2,)), by_type(1), by_in(2), by_call(lambda: 5))\n",
    );
    assert_ok_run("i305_ok", ok, &["3 2 3 5"]);
}
