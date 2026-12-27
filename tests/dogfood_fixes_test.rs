//! Regression tests for compiler/stdlib improvements found during TyDB dogfooding.

mod common;

use common::{assert_ok_run_no_ruff, TempDir};
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::codegen::emit_python;
use tython::diagnostics::Severity;

fn err_codes(src: &str) -> Vec<String>
{
    check_source(src, "dogfood.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code.to_string())
        .collect()
}

fn err_msgs(src: &str) -> Vec<(String, String)>
{
    check_source(src, "dogfood.typy").diagnostics.into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code.to_string(), d.message))
        .collect()
}

#[test]
fn str_encode_decode_and_alignment_methods()
{
    let ok = concat!(
        "const b1: bytes = \"hi\".encode()\n",
        "const b2: bytes = \"hi\".encode(\"utf-8\")\n",
        "const b3: bytes = \"hi\".encode(\"utf-8\", \"ignore\")\n",
        "const s1: str = b2.decode()\n",
        "const s2: str = b2.decode(\"utf-8\", \"strict\")\n",
        "const pad: str = \"a\".ljust(4) + \"|\" + \"b\".rjust(4, \"0\") + \"|\" + \"c\".center(5, \"-\")\n",
        "print(s1, s2, len(b1) + len(b3), pad)\n",
    );
    assert_ok_run_no_ruff("dogfood_str", ok, &["hi hi 4 a   |000b|--c--"]);

    assert!(err_codes("const x = \"a\".encode(123)\n").contains(&"TY204".to_string()));
    assert!(err_codes("const x = \"a\".ljust(\"4\")\n").contains(&"TY204".to_string()));
    assert!(err_codes("const x = b\"a\".decode(1)\n").contains(&"TY204".to_string()));
}

#[test]
fn dict_pop_with_optional_or_heterogeneous_default()
{
    let ok = concat!(
        "let d: dict[str, int] = {\"a\": 1, \"b\": 2}\n",
        "const x: int = d.pop(\"a\")\n",
        "const y: int | None = d.pop(\"z\", None)\n",
        "const z: int | str = d.pop(\"b\", \"missing\")\n",
        "print(x, y, z)\n",
    );
    assert_ok_run_no_ruff("dogfood_pop", ok, &["1 None 2"]);

    let inv = "def f(d: dict[str, int]) -> int:\n    if \"a\" in d:\n        const _v = d.pop(\"a\", None)\n        return d[\"a\"]\n    return 0\n";
    assert!(err_codes(inv).contains(&"TY207".to_string()), "inv: {:?}", err_msgs(inv));

    let bad_k = "def f(d: dict[str, int]) -> int | None:\n    return d.pop(123, None)\n";
    assert!(err_codes(bad_k).contains(&"TY204".to_string()), "bad_k: {:?}", err_msgs(bad_k));
}

#[test]
fn int_then_float_narrowing_preserves_soundness()
{
    let seq = concat!(
        "type Val = int | float | str | bool | None\n",
        "def tag(v: Val) -> str:\n",
        "    if v is None:\n        return \"none\"\n",
        "    if isinstance(v, bool):\n        return \"bool\"\n",
        "    if isinstance(v, int):\n        return \"int\"\n",
        "    if isinstance(v, float):\n        return \"float\"\n",
        "    return v.upper()\n",
        "print(tag(None), tag(True), tag(1), tag(1.5), tag(\"ok\"))\n",
    );
    assert_ok_run_no_ruff("dogfood_narrow", seq, &["none bool int float OK"]);

    let boolop = "def f(v: int | float | str) -> str:\n    if not isinstance(v, int) and not isinstance(v, float):\n        return v.upper()\n    return \"num\"\nprint(f(\"ab\"), f(1), f(2.0))\n";
    assert_ok_run_no_ruff("dogfood_narrow_and", boolop, &["AB num num"]);

    // Existing #30 guarantee: float alone must NOT eliminate int.
    let flt_only = "def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n";
    assert!(!err_codes(flt_only).is_empty(), "flt_only must stay rejected");

    // Reassigning v must clear excluded_int.
    let reassign = "def f(v: int | float | str) -> str:\n    if isinstance(v, int):\n        return \"i\"\n    v = 1\n    if isinstance(v, float):\n        return \"f\"\n    return v.upper()\n";
    assert!(!err_codes(reassign).is_empty(), "reassign must clear excluded_int");

    // Global mutation must clear excluded_int.
    let gl_mut = "let gv: int | float | str = \"a\"\ndef set_int() -> None:\n    gv = 1\ndef f() -> str:\n    if isinstance(gv, int):\n        return \"i\"\n    set_int()\n    if isinstance(gv, float):\n        return \"f\"\n    return gv.upper()\n";
    assert!(!err_codes(gl_mut).is_empty(), "gl_mut must clear excluded_int");
}

#[test]
fn codegen_avoids_unimported_inferred_types()
{
    let tmp = TempDir::new("dogfood_f821");
    tmp.write("models.typy", concat!(
        "from dataclasses import dataclass\n",
        "@dataclass(frozen=True)\nclass Lit:\n    v: int\n",
        "@dataclass(frozen=True)\nclass Text:\n    s: str\n",
        "type Node = Lit | Text\n",
        "class Hidden:\n    n: int\n    def __init__(self, n: int) -> None:\n        self.n = n\n",
        "class Holder:\n    public node: Node | None\n    public hidden: Hidden | None\n",
        "    def __init__(self, node: Node | None, hidden: Hidden | None) -> None:\n",
        "        self.node = node\n        self.hidden = hidden\n",
    ));
    let app_src = concat!(
        "from models import Holder, Node\n",
        "def run(h: Holder) -> int:\n",
        "    const n = h.node\n",
        "    const hd = h.hidden\n",
        "    if hd is not None:\n        return hd.n\n",
        "    if n is None:\n        return 0\n",
        "    return 1\n",
    );
    let app_p = tmp.write("app.typy", app_src);
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    let res = check_source_with_loader(app_src, app_p.to_str().unwrap(), &mut loader);
    assert!(res.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:?}", res.diagnostics);
    let py = emit_python(&res, false);
    assert!(py.contains("n: Final[Node | None] = h.node"), "expected alias Node | None, got:\n{py}");
    assert!(py.contains("hd: Final = h.hidden"), "expected opaque Final for Hidden, got:\n{py}");
    assert!(!py.contains("Hidden"), "Hidden must not appear in emitted app.py:\n{py}");
    assert!(!py.contains("Lit") && !py.contains("Text"), "unimported union members must not leak:\n{py}");
}
