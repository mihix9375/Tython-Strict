//! Syntax regression tests (#2, #16, #21, #44–#45, #54, #63, #67–#68, #94, #96, #113, #122, #125, #132, #174, #178, #247).

use std::process::Command;
use std::time::Instant;

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes, TempDir};
use tython::analysis::checker::check_source;

#[test]
fn test_issue_02_fstring_conversion()
{
    let s2 = "const S: str = \"x\"\nprint(f\"{S!r}|{S!s}|{S!a}|{S!r:>4}\")\n";
    assert_ok_run("iss02", s2, &["'x'|x|'x'| 'x'"]);
}

#[test]
fn test_issue_16_bom_and_21_deep_expressions()
{
    assert_ok_run("iss16", "\u{feff}const X: int = 1\nprint(X)\n", &["1"]);
    let parens = format!("const X: int = {0}1{1}\nprint(X)\n", "(".repeat(200), ")".repeat(200));
    assert!(check_source(&parens, "p200.typy").diagnostics.is_empty());
    let brackets = format!("const X = {0}1{1}\nprint(X)\n", "[".repeat(200), "]".repeat(200));
    assert!(check_source(&brackets, "b200.typy").diagnostics.is_empty());
    let mut terms = Vec::with_capacity(2000);
    for _ in 0..2000 { terms.push("1"); }
    let sum2000 = format!("const X: int = {}\nprint(X)\n", terms.join("+"));
    let res_sum = assert_ok_run_no_ruff("iss21_sum", &sum2000, &["2000"]);
    assert!(res_sum.diagnostics.is_empty());
    assert!(check_source(&format!("const X: int = {}1\n", "-".repeat(1000)), "neg1000.typy").diagnostics.is_empty());
    assert!(check_source(&format!("const B: bool = {}True\n", "not ".repeat(1000)), "not1000.typy").diagnostics.is_empty());
    assert_eq!(codes(&format!("const X: int = {0}1{1}\n", "(".repeat(300), ")".repeat(300))), vec!["TY001"]);
    let tmp = TempDir::new("iss21_bin");
    let p_sum = tmp.write("sum2000.typy", &sum2000);
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["check", p_sum.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn test_issue_44_45_escapes_and_default_param_order()
{
    let esc = "print(len(\"\\a\"), len(\"\\b\"), len(\"\\f\"), len(\"\\v\"), len(\"\\101\"), len(\"\\N{BULLET}\"))\n";
    assert_ok_run("iss44", esc, &["1 1 1 1 1 1"]);
    assert_eq!(codes("def f(a: int = 1, b: int) -> int:\n    return b\n"), vec!["TY001"]);
}

#[test]
fn test_issue_54_big_ints()
{
    let big = concat!(
        "const A: int = 9223372036854775808\n",
        "const B: int = 0xFFFFFFFFFFFFFFFF\n",
        "const C: int = -9223372036854775808\n",
        "print(A, B, C)\n",
    );
    assert_ok_run("iss54", big, &["9223372036854775808 18446744073709551615 -9223372036854775808"]);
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

#[test]
fn test_issue_67_68_escapes_and_bytes()
{
    assert_ok_run_no_ruff("iss67", "print(f\"\\x41\\u0042\\\\N{{SPACE}}\")\n", &["AB\\N{SPACE}"]);
    assert_ok_run_no_ruff("iss68", "const b: bytes = b\"\\u0041\"\nprint(len(b), b == b\"\\\\u0041\")\n", &["6 True"]);
}

#[test]
fn test_issue_94_96_113_122_fstring_octal_and_syntax()
{
    assert_ok_run_no_ruff("iss94", "const n: int = 7\nprint(f\"{n=}\", f\"{n:\\\">4}\")\n", &["n=7", "\"\"\"7"]);
    assert_ok_run_no_ruff("iss96", "const t: tuple[()] = ()\nprint(1.e2, t)\n", &["100.0 ()"]);
    assert_ok_run_no_ruff("iss113", "print(ord(\"\\400\"))\n", &["256"]);
    assert_ok_run_no_ruff("iss122_semi", "const a: int = 1; const b: int = 2\nprint(a, b)\n", &["1 2"]);
    assert_ok_run_no_ruff("iss122_star", "const xs: list[int] = [1, 2, 3]\nlet h: int = 0\nlet r: list[int] = []\nh, *r = xs\nprint(h, r)\n", &["1 [2, 3]"]);
    assert_ok_run_no_ruff("iss122_type", "print(type(1).__name__)\n", &["int"]);
    assert_ok_run("iss122_cplx", "const z = 1.5j\nprint(z)\n", &["1.5j"]);
    assert!(codes("def g() -> int:\n    yield 1\n").contains(&"TY001".to_string()));
    assert!(codes("def g() -> int:\n    yield from [1]\n").contains(&"TY001".to_string()));
    assert!(codes("type(\"X\", (), {})\n").contains(&"TY301".to_string()));
}

#[test]
fn test_issue_125_132_174_178_247_unicode_and_fspec()
{
    assert_ok_run_no_ruff("iss125", "print(f\"\\N{LATIN SMALL LETTER A}|\\N{SPACE}|\")\n", &["a| |"]);
    assert_ok_run("iss132_fill", "const x: int = 5\nprint(f\"[{x:=^9}]\")\n", &["[====5====]"]);
    assert_ok_run("iss132_align", "const x: int = 5\nprint(f\"[{x:=5}]\")\n", &["[    5]"]);
    assert!(codes("print(len(\"\\N{LATIN SMALL LETTER A WITH MACRON AND GRAVE}\"))\n").contains(&"TY001".to_string()));
    assert!(codes("print(f\"\\N{LATIN SMALL LETTER A WITH MACRON AND GRAVE}\")\n").contains(&"TY001".to_string()));
    assert_ok_run("iss174_ok", "print(len(\"\\N{BULLET}\"))\n", &["1"]);

    let names = [
        "BOX DRAWINGS LIGHT HORIZONTAL", "BOX DRAWINGS HEAVY HORIZONTAL", "BOX DRAWINGS LIGHT VERTICAL",
        "BOX DRAWINGS HEAVY VERTICAL", "BOX DRAWINGS LIGHT TRIPLE DASH HORIZONTAL", "BOX DRAWINGS HEAVY TRIPLE DASH HORIZONTAL",
        "BOX DRAWINGS LIGHT TRIPLE DASH VERTICAL", "BOX DRAWINGS HEAVY TRIPLE DASH VERTICAL", "BOX DRAWINGS LIGHT QUADRUPLE DASH HORIZONTAL",
        "BOX DRAWINGS HEAVY QUADRUPLE DASH HORIZONTAL", "BOX DRAWINGS LIGHT QUADRUPLE DASH VERTICAL", "BOX DRAWINGS HEAVY QUADRUPLE DASH VERTICAL",
        "BOX DRAWINGS LIGHT DOWN AND RIGHT", "BOX DRAWINGS DOWN LIGHT AND RIGHT HEAVY", "BOX DRAWINGS DOWN HEAVY AND RIGHT LIGHT",
        "BOX DRAWINGS HEAVY DOWN AND RIGHT", "BOX DRAWINGS LIGHT DOWN AND LEFT", "BOX DRAWINGS DOWN LIGHT AND LEFT HEAVY",
        "BOX DRAWINGS DOWN HEAVY AND LEFT LIGHT", "BOX DRAWINGS HEAVY DOWN AND LEFT",
    ];
    let lit: String = names.iter().map(|n| format!("\\N{{{n}}}")).collect();
    let src = format!("const s: str = \"{lit}\"\nprint(len(s))\n");
    let t0 = Instant::now();
    let res = check_source(&src, "iss178.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    assert!(t0.elapsed().as_secs_f64() < 3.0, "too slow: {:?}", t0.elapsed());
    assert_ok_run("iss178", &src, &["20"]);

    assert!(err_codes("x: int = 3\nprint(f\"{x:\\N{NOT A NAME}>5}\")\n").contains(&"TY001".to_string()));
    assert!(err_codes("def f(s: str) -> int:\n    match s:\n        case \"\\N{BULLET}\":\n            return 1\n        case _:\n            return 0\nprint(f(\"\\u2022\"))\n").is_empty());
}
