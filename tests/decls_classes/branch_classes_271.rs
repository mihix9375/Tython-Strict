//! Regression tests for #271 (`if`/`else` conditional classes with the same name).

use crate::common::{assert_ok_run, err_codes, has_err, no_err};
use tython::analysis::checker::check_source;
use tython::codegen::{emit_pyi, emit_python};

const REPRO_271: &str = concat!(
    "import sys\n",
    "if len(sys.argv) > 5:\n",
    "    class K:\n        public v: int = 1\n",
    "else:\n",
    "    class K:\n        public v: int = 2\n",
    "class L(K):\n    pass\n",
    "def f(k: K | int) -> int:\n",
    "    if isinstance(k, K):\n        return k.v\n",
    "    return k\n",
    "def g(k: K | int) -> int:\n",
    "    match k:\n",
    "        case K():\n            return k.v\n",
    "        case int():\n            return k\n",
    "print(L().v, f(K()), g(K()))\n",
);

#[test]
fn issue_271_branch_class_inheritance_isinstance_match_and_run()
{
    let res = check_source(REPRO_271, "r1.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert_ok_run("i271_main", REPRO_271, &["2 2 2"]);
    let (py, pyi) = (emit_python(&res, false), emit_pyi(&res));
    assert!(!py.contains("K | K") && !pyi.contains("K | K"), "py={py}\npyi={pyi}");
    assert!(!py.contains("::") && !pyi.contains("::"), "py={py}\npyi={pyi}");
    assert!(pyi.contains("class K:"), "pyi={pyi}");
}

#[test]
fn issue_271_peripherals_subtyping_narrowing_kwd_boundary_hetero_and_prebind()
{
    let sub_and_narrow = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n",
        "    class K:\n        public v: int = 1\n",
        "else:\n",
        "    class K:\n        public v: int = 2\n",
        "class L(K):\n    pass\n",
        "def f(k: K | int) -> int:\n",
        "    if isinstance(k, L):\n        return k.v\n",
        "    if isinstance(k, K):\n        return k.v\n",
        "    return k\n",
        "def g(k: K | int) -> int:\n",
        "    match k:\n",
        "        case K(v=val):\n            return val\n",
        "        case int():\n            return k\n",
        "def take_k(k: K) -> int:\n    return k.v\n",
        "@boundary\ndef bnd(k: K) -> int:\n    return k.v\n",
        "print(f(L()), g(L()), take_k(L()), bnd(L()), issubclass(L, K))\n",
    );
    let res = check_source(sub_and_narrow, "p271.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let py = emit_python(&res, true);
    assert!(!py.contains("('union', K, K)"), "py={py}");
    assert_ok_run("i271_peri", sub_and_narrow, &["2 2 2 2 True"]);

    let hetero_ok = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n",
        "    class K:\n        public v: int = 1\n",
        "else:\n",
        "    class K:\n        public v: str = \"s\"\n",
        "class L(K):\n    pass\n",
        "def f(x: L) -> int | str:\n    return x.v\n",
    );
    assert!(no_err(hetero_ok), "{:?}", err_codes(hetero_ok));

    let hetero_only_one = concat!(
        "import sys\n",
        "if len(sys.argv) > 5:\n",
        "    class K:\n        public v: int = 1\n",
        "        public only_a: int = 3\n",
        "else:\n",
        "    class K:\n        public v: int = 2\n",
        "class L(K):\n    pass\n",
        "def f(x: L) -> int:\n    return x.only_a\n",
    );
    assert!(has_err(hetero_only_one, "TY204"), "{:?}", err_codes(hetero_only_one));

    let prebind_fn = concat!(
        "import sys\n",
        "def make_k() -> K:\n    return K()\n",
        "if len(sys.argv) > 5:\n",
        "    class K:\n        public v: int = 1\n",
        "else:\n",
        "    class K:\n        public v: int = 2\n",
        "print(make_k().v)\n",
    );
    assert_ok_run("i271_pre", prebind_fn, &["2"]);
}
