//! Regression tests covering Issues #56 through #63.

mod common;

use std::fs;
use std::process::Command;
use common::{assert_ok_run, assert_ok_run_no_ruff, codes, TempDir};
use tython::analysis::checker::check_source_with_loader;
use tython::analysis::module_loader::ModuleLoader;

const TYTHON: &str = env!("CARGO_BIN_EXE_tython");

#[test]
fn test_issue_56_57_58_59_62_exceptions_generic_bases_stdlib_builtins_rel_import()
{
    let exc_ok = "def show(e: Exception) -> str:\n    return str(e)\nprint(show(ValueError(\"a\")))\n";
    assert_ok_run("iss56", exc_ok, &["a"]);
    assert!(codes("def stop(e: StopIteration) -> None:\n    pass\n").is_empty());

    let gen_base = concat!(
        "class A[T]:\n    public v: T\n    def __init__(self, v: T) -> None:\n        self.v = v\n",
        "class B(A[int]):\n    pass\n",
        "const b: B = B(41)\nprint(b.v + 1)\n",
    );
    assert_ok_run("iss57", gen_base, &["42"]);

    assert_ok_run("iss58", "import math\nprint(int(math.sqrt(9.0)))\n", &["3"]);

    assert_eq!(codes("const d = dict()\n"), vec!["TY201"]);
    assert_ok_run_no_ruff("iss59_dict0", "const d0: dict[str, int] = dict()\nprint(d0)\n", &["{}"]);
    let builtins_ok = concat!(
        "const tup: tuple[int, int] = (1, 2)\n",
        "const xs: list[int] = [1]\n",
        "const pairs: list[tuple[str, int]] = [(\"a\", 1)]\n",
        "const d1 = dict(pairs)\n",
        "print(max(1, 2), min(1, 2), sum([1, 2]))\n",
        "print(list(tup), set(xs), tuple(xs), d1.get(\"a\"))\n",
        "const it = iter([7, 8])\nprint(next(it), pow(2, 3), divmod(7, 3))\n",
    );
    assert_ok_run("iss59", builtins_ok, &["2 1 3", "[1, 2] {1} (1,) 1", "7 8 (2, 1)"]);

    let tmp = TempDir::new("iss62");
    let main_p = tmp.0.join("repro.typy");
    let mut loader = ModuleLoader::default();
    let res = check_source_with_loader("from .nosuch import zz\n", main_p.to_str().unwrap(), &mut loader);
    assert!(res.diagnostics.iter().any(|d| d.code == "TY104"), "{:?}", res.diagnostics);
}

#[test]
fn test_issue_60_61_build_collisions_and_overwrite_protection()
{
    let tmp = TempDir::new("iss60");
    let a = tmp.write("a/x.typy", "print(\"A\")\n");
    let b = tmp.write("b/x.typy", "print(\"B\")\n");
    let out_d = tmp.0.join("out");
    let col = Command::new(TYTHON)
        .args(["build", a.parent().unwrap().to_str().unwrap(), b.parent().unwrap().to_str().unwrap(), "-o", out_d.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(col.status.code(), Some(1));
    assert!(!out_d.join("x.py").exists());

    let app_ty = tmp.write("app.typy", "print(1)\n");
    let app_py = tmp.write("app.py", "# hand-written\n");
    let refuse = Command::new(TYTHON).args(["build", app_ty.to_str().unwrap()]).output().unwrap();
    assert_eq!(refuse.status.code(), Some(1));
    assert_eq!(fs::read_to_string(&app_py).unwrap(), "# hand-written\n");

    let forced = Command::new(TYTHON).args(["build", app_ty.to_str().unwrap(), "--force"]).output().unwrap();
    assert!(forced.status.success(), "{}", String::from_utf8_lossy(&forced.stderr));
    let rebuild = Command::new(TYTHON).args(["build", app_ty.to_str().unwrap()]).output().unwrap();
    assert!(rebuild.status.success(), "{}", String::from_utf8_lossy(&rebuild.stderr));
}

#[test]
fn test_issue_63_common_python_syntax()
{
    let syn_ok = concat!(
        "class Ctx:\n    def __enter__(self) -> int:\n        return 5\n    def __exit__(self, a: unknown, b: unknown, c: unknown) -> None:\n        pass\n",
        "with Ctx() as v:\n    assert v == 5\n",
        "const d: dict[str, int] = {\"a\": 1}\ndel d[\"a\"]\n",
        "let g: int = 1\ndef bump() -> None:\n    global g\n    g += 2\nbump()\n",
        "const fn = lambda x: x\nlet a: int = 0\nlet b: int = 0\na = b = 3\n",
        "print(g, fn(4), a, b, (n := 7), n, [*[1], 2])\n",
        "for k in [1]:\n    if k == 99:\n        break\nelse:\n    print(\"FOR_ELSE\")\n",
        "try:\n    let _ok: int = 1\nexcept ValueError as err:\n    print(err)\nelse:\n    print(\"TRY_ELSE\")\n",
        "try:\n    raise ValueError(\"e\") from None\nexcept ValueError:\n    print(\"RAISE_FROM\")\n",
    );
    assert_ok_run("iss63", syn_ok, &["3 4 3 3 7 7 [1, 2]", "FOR_ELSE", "TRY_ELSE", "RAISE_FROM"]);
    assert_eq!(codes("def gen() -> int:\n    yield 1\n"), vec!["TY001"]);
}
