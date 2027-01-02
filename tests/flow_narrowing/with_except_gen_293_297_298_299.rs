//! Regression tests for #293 (`with` suppression), #297 (`except*`), #298 (generators/async), and #299 (`@contextmanager`).

use crate::common::{assert_ok_run, codes, has_err};

#[test]
fn issue_293_suppressing_with_requires_return()
{
    let sup = "from contextlib import suppress\ndef f() -> int:\n    with suppress(ValueError):\n        return int('x')\n";
    assert!(has_err(sup, "TY208"), "{:?}", codes(sup));

    let custom_bool = concat!(
        "class S:\n    def __enter__(self) -> None:\n        return None\n",
        "    def __exit__(self, *a: object) -> bool:\n        return True\n",
        "def f() -> int:\n    with S():\n        return 1\n",
    );
    assert!(has_err(custom_bool, "TY208"), "{:?}", codes(custom_bool));

    let custom_none = concat!(
        "class N:\n    def __enter__(self) -> None:\n        return None\n",
        "    def __exit__(self, *a: object) -> None:\n        return None\n",
        "def f() -> int:\n    with N():\n        return 1\n",
        "print(f())\n",
    );
    assert_ok_run("i293_none", custom_none, &["1"]);
}

#[test]
fn issue_297_except_star_rules_chaining_and_attrs()
{
    let ret_star = "def f() -> int:\n    try:\n        raise ValueError('v')\n    except* ValueError:\n        return 1\n";
    assert!(has_err(ret_star, "TY204"), "{:?}", codes(ret_star));

    let mix_star = "try:\n    pass\nexcept ValueError:\n    pass\nexcept* TypeError:\n    pass\n";
    assert!(has_err(mix_star, "TY001"), "{:?}", codes(mix_star));

    let catch_eg = "try:\n    raise ExceptionGroup('g', [ValueError('v')])\nexcept* ExceptionGroup:\n    pass\n";
    assert!(has_err(catch_eg, "TY204"), "{:?}", codes(catch_eg));

    let chain = concat!(
        "def f() -> None:\n    let x: int | None = 1\n",
        "    try:\n        raise ExceptionGroup('g', [ValueError('v'), TypeError('t')])\n",
        "    except* ValueError:\n        x = None\n",
        "    except* TypeError:\n        print(x + 1)\n",
    );
    assert!(!codes(chain).is_empty(), "expected error after chained except* mutation");

    let attrs = concat!(
        "try:\n    raise ExceptionGroup('g', [ValueError('a')])\n",
        "except* ValueError as eg:\n    print(eg.message, len(eg.exceptions))\n",
    );
    assert_ok_run("i297_attrs", attrs, &["g 1"]);
}

#[test]
fn issue_298_generators_async_comps_and_builtins()
{
    let in_gen = concat!(
        "from collections.abc import Iterator\nlet g: int | None = 1\n",
        "def clear() -> Iterator[int]:\n    global g\n    g = None\n    yield 1\n",
        "def f() -> None:\n    const it = clear()\n    if g is not None:\n        if 1 in it:\n            print(g + 1)\n",
    );
    assert!(!codes(in_gen).is_empty(), "expected invalidation on `in` generator");

    let genexp = "let x: int | None = 1\nif x is not None:\n    const it = (x + i for i in range(2))\n    x = None\n    print(list(it))\n";
    assert!(!codes(genexp).is_empty(), "expected genexpr to drop mutable outer narrowing");

    let await_gen = "import asyncio\nasync def sq(i: int) -> int:\n    return i\nasync def main() -> None:\n    print(sum(await sq(i) for i in range(3)))\n";
    assert!(has_err(await_gen, "TY204"), "{:?}", codes(await_gen));

    let yield_comp = "from collections.abc import Iterator\ndef g() -> Iterator[int]:\n    const xs = [(yield i) for i in range(3)]\n";
    assert!(has_err(yield_comp, "TY204"), "{:?}", codes(yield_comp));

    let async_comp = concat!(
        "import asyncio\nfrom collections.abc import AsyncIterator\n",
        "async def ag() -> AsyncIterator[int]:\n    yield 1\n",
        "async def main() -> None:\n    print([x async for x in ag()])\n",
        "asyncio.run(main())\n",
    );
    assert_ok_run("i298_acomp", async_comp, &["[1]"]);

    let empty_gen = "from collections.abc import Iterator\ndef g() -> Iterator[int]:\n    return\n    yield\nprint(list(g()))\n";
    assert_ok_run("i298_empty", empty_gen, &["[]"]);

    let stop_async = "async def stop() -> None:\n    raise StopAsyncIteration\n";
    assert!(codes(stop_async).is_empty(), "{:?}", codes(stop_async));
}

#[test]
fn issue_299_contextmanager_alias_decorator_sequential_and_narrow()
{
    let src = concat!(
        "import threading\n",
        "from collections.abc import Iterator\n",
        "from contextlib import AbstractContextManager, contextmanager as ctx, nullcontext\n",
        "@ctx\ndef log() -> Iterator[None]:\n    yield\n",
        "@log()\ndef f() -> None:\n    print(1)\n",
        "@ctx\ndef cm() -> Iterator[int]:\n    yield 1\n",
        "def use(c: AbstractContextManager[int]) -> int:\n    with c as v:\n        return v + 1\n    return 0\n",
        "def locked() -> int:\n    let x: int | None = None\n    const lk = threading.Lock()\n    with lk:\n        x = 1\n    return x\n",
        "f()\nwith nullcontext(1) as a, nullcontext(a + 1) as b:\n    print(b, use(cm()), locked())\n",
    );
    assert_ok_run("i299_cm", src, &["1", "2 2 1"]);
}
