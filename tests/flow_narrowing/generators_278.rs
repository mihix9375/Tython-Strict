//! Regression tests for #278 (sync/async generators, yield from, context managers, and yield invalidation).

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, has_err, no_err};

#[test]
fn issue_278_sync_generators_yield_from_and_iter()
{
    let sync_gen = concat!(
        "from collections.abc import Iterator\n",
        "def count(n: int) -> Iterator[int]:\n",
        "    for i in range(n):\n        yield i\n",
        "print(list(count(3)))\n",
    );
    assert_ok_run_no_ruff("i278_sync", sync_gen, &["[0, 1, 2]"]);

    let sync_ruff = concat!(
        "from collections.abc import Iterator\n",
        "def count1(n: int) -> Iterator[int]:\n",
        "    for i in range(n):\n        yield i + 1\n",
        "print(list(count1(3)))\n",
    );
    assert_ok_run("i278_sync_ruff", sync_ruff, &["[1, 2, 3]"]);

    let bad_yield = concat!(
        "from collections.abc import Iterator\n",
        "def count() -> Iterator[int]:\n    yield \"bad\"\n",
    );
    assert!(has_err(bad_yield, "TY204"), "{:?}", codes(bad_yield));

    let yield_from = concat!(
        "from collections.abc import Iterator\n",
        "def both() -> Iterator[int]:\n    yield from [1, 2]\n    yield 3\n",
        "print(list(both()))\n",
    );
    assert_ok_run("i278_yf", yield_from, &["[1, 2, 3]"]);

    let bag_iter = concat!(
        "from collections.abc import Iterator\n",
        "class Bag:\n    def __iter__(self) -> Iterator[int]:\n        yield 1\n",
        "for x in Bag():\n    print(x)\n",
    );
    assert_ok_run("i278_iter", bag_iter, &["1"]);
}

#[test]
fn issue_278_contextmanager_async_generator_and_send_type()
{
    let cm_src = concat!(
        "from contextlib import contextmanager\nfrom collections.abc import Iterator\n",
        "@contextmanager\ndef opened(name: str) -> Iterator[str]:\n",
        "    print(\"open\")\n    yield name\n    print(\"close\")\n",
        "with opened(\"a\") as n:\n    print(n)\n",
    );
    assert_ok_run("i278_cm", cm_src, &["open", "a", "close"]);

    let acm_src = concat!(
        "import asyncio\nfrom contextlib import asynccontextmanager\nfrom collections.abc import AsyncIterator\n",
        "@asynccontextmanager\nasync def aopened(name: str) -> AsyncIterator[str]:\n",
        "    print(\"aopen\")\n    yield name\n    print(\"aclose\")\n",
        "async def main() -> None:\n    async with aopened(\"b\") as n:\n        print(n)\n",
        "asyncio.run(main())\n",
    );
    assert_ok_run("i278_acm", acm_src, &["aopen", "b", "aclose"]);

    let async_gen = concat!(
        "import asyncio\nfrom collections.abc import AsyncIterator\n",
        "async def ticks() -> AsyncIterator[int]:\n    yield 1\n",
        "async def main() -> None:\n    async for t in ticks():\n        print(t)\n",
        "asyncio.run(main())\n",
    );
    assert_ok_run("i278_agen", async_gen, &["1"]);

    let gen_send = concat!(
        "from collections.abc import Generator\n",
        "def acc() -> Generator[int, str, bool]:\n",
        "    const s: str = yield 1\n    return len(s) > 0\n",
        "const g = acc()\nprint(next(g))\n",
    );
    assert_ok_run("i278_gsend", gen_send, &["1"]);
}

#[test]
fn issue_278_yield_invalidates_module_and_nonlocal_narrowing()
{
    let mod_inv = concat!(
        "from collections.abc import Iterator\n",
        "let g: int | None = 1\n",
        "def gen() -> Iterator[int]:\n",
        "    if g is not None:\n        yield 0\n        yield g + 1\n",
    );
    assert!(has_err(mod_inv, "TY206"), "{:?}", codes(mod_inv));

    let nl_inv = concat!(
        "from collections.abc import Iterator\n",
        "def outer() -> int:\n",
        "    let x: int | None = 1\n",
        "    def gen() -> Iterator[int]:\n",
        "        if x is not None:\n            yield 0\n            yield x + 1\n",
        "    return list(gen())[0]\n",
    );
    assert!(has_err(nl_inv, "TY206"), "{:?}", codes(nl_inv));

    let union_inv = concat!(
        "from collections.abc import Iterator\n",
        "let u: int | str = 1\n",
        "def gen() -> Iterator[int]:\n",
        "    if isinstance(u, int):\n        yield 0\n        yield u + 1\n",
    );
    assert!(has_err(union_inv, "TY204"), "{:?}", codes(union_inv));

    let const_ok = concat!(
        "from collections.abc import Iterator\n",
        "const C: int | None = 1\n",
        "def gen() -> Iterator[int]:\n",
        "    if C is not None:\n        yield 0\n        yield C + 1\n",
    );
    assert!(no_err(const_ok), "{:?}", codes(const_ok));
}
