//! Regression tests for #301 (generics inference, `**P` forwarding, bounds, defaults).

use crate::common::{assert_ok_run, codes, has_err};

#[test]
fn issue_301_paramspec_missing_forward_rejected()
{
    let bad = concat!(
        "from collections.abc import Callable\n",
        "def run[**P](f: Callable[P, int], *args: P.args, **kwargs: P.kwargs) -> int:\n    return f()\n",
        "def g(a: str) -> int:\n    return len(a)\n",
        "print(run(g, 'a'))\n",
    );
    assert!(has_err(bad, "TY204"), "{:?}", codes(bad));
}

#[test]
fn issue_301_union_unwrap_lambda_retry_class_ps_isinstance_and_bounds()
{
    let src = concat!(
        "from collections.abc import Callable\n",
        "def unwrap[T](x: T | None) -> T:\n    if x is None:\n        raise ValueError()\n    return x\n",
        "def g(v: int | None) -> int:\n    return unwrap(v) + 1\n",
        "def apply[T, U](f: Callable[[T], U], x: T) -> U:\n    return f(x)\n",
        "def retry[**P, R](n: int) -> Callable[[Callable[P, R]], Callable[P, R]]:\n",
        "    def d(f: Callable[P, R]) -> Callable[P, R]:\n        return f\n    return d\n",
        "@retry(3)\ndef add(a: int) -> int:\n    return a\n",
        "class W[**P]:\n    public f: Callable[P, int]\n    def __init__(self, f: Callable[P, int]) -> None:\n        self.f = f\n",
        "    def call(self, *args: P.args, **kwargs: P.kwargs) -> int:\n        return self.f(*args, **kwargs)\n",
        "class A[T]:\n    pass\n",
        "def chk(x: A[int] | str) -> str:\n    if isinstance(x, A):\n        return 'a'\n    return x\n",
        "def tot[T: list[int]](a: T) -> int:\n    return len(a)\n",
        "print(g(1), apply(lambda v: v + 1, 2) + 1, add(1) + 1, chk(A[int]()), tot([1, 2]))\n",
    );
    assert_ok_run("i301_all", src, &["2 4 2 a 2"]);
}
