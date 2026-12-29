//! Regression tests for #268 (pretty diagnostics, `--format`, sorting, dedup, hints, poison).

use std::process::Command;

use crate::common::TempDir;
use tython::analysis::checker::check_source;
use tython::diagnostics::{Diagnostic, Severity};

const TYTHON: &str = env!("CARGO_BIN_EXE_tython");

const ISSUE_268_A: &str = concat!(
    "def total(prices: list[int]) -> int:\n",
    "    s = 0\n",
    "    for p in prices:\n",
    "        s = s + p\n",
    "    return s\n",
    "\n",
    "print(total(\"3\"))\n",
);

#[test]
fn issue_268_sort_dedup_hint_and_sibling_scopes()
{
    let res = check_source(ISSUE_268_A, "a.typy");
    let summary: Vec<(&str, usize, usize)> = res.diagnostics.iter().map(|d| (d.code.as_str(), d.line, d.col)).collect();
    assert_eq!(summary, vec![("TY202", 2, 5), ("TY204", 7, 13)], "{:?}", res.diagnostics);
    assert!(res.diagnostics[0].hint.as_deref().is_some_and(|h| h.contains("let s =")));

    let siblings = concat!(
        "def f() -> int:\n    s = 0\n    return s\n",
        "def g() -> int:\n    s = 1\n    return s\n",
    );
    let sres = check_source(siblings, "sib.typy");
    let lines: Vec<(&str, usize)> = sres.diagnostics.iter().map(|d| (d.code.as_str(), d.line)).collect();
    assert_eq!(lines, vec![("TY202", 2), ("TY202", 5)], "{:?}", sres.diagnostics);

    let const_rebind = check_source("const x = 1\nx = 2\n", "c.typy");
    assert_eq!(const_rebind.diagnostics.len(), 1);
    assert_eq!(const_rebind.diagnostics[0].code, "TY203");
    assert!(const_rebind.diagnostics[0].hint.as_deref().is_some_and(|h| h.contains("let")));
}

#[test]
fn issue_268_no_cascading_unknown_errors()
{
    let cases = [
        ("attr", "let x: int = (5).foo\n", "TY204"),
        ("call", "let x: int = (5)()\n", "TY204"),
        ("sub", "let x: int = (5)[0]\n", "TY204"),
        ("tup_oob", "const t: tuple[int] = (1,)\nlet x: int = t[2]\n", "TY204"),
        ("sorted_key", "const xs = sorted([1, 2], key=123)\n", "TY204"),
        ("for_non_iter", "for p in 5:\n    const q: int = p + 1\n", "TY204"),
        ("with_non_cm", "with 5 as c:\n    const q: int = c + 1\n", "TY204"),
        ("unpack_arity", "let a: int = 0\nlet b: int = 0\na, b = (1,)\nconst q: int = a + b\n", "TY204"),
        ("next_non_iter", "let x: int = next(5)\n", "TY204"),
    ];
    for (name, src, code) in cases
    {
        let ds = check_source(src, "p.typy").diagnostics;
        let codes: Vec<&str> = ds.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, vec![code], "{name}: unexpected diagnostics {ds:?}");
    }
    let miss_ret = check_source("def f(x: int) -> int:\n    (5).foo\n", "mr.typy").diagnostics;
    let mr_codes: Vec<&str> = miss_ret.iter().map(|d| d.code.as_str()).collect();
    assert!(mr_codes.contains(&"TY204") && mr_codes.contains(&"TY208"), "{miss_ret:?}");
}

#[test]
fn issue_268_cli_pretty_short_and_invalid_format()
{
    let tmp = TempDir::new("diag268");
    let a = tmp.write("a.typy", ISSUE_268_A);
    let a_s = a.to_str().unwrap();

    let pretty = Command::new(TYTHON).args(["check", a_s]).output().unwrap();
    assert_eq!(pretty.status.code(), Some(1));
    let perr = String::from_utf8_lossy(&pretty.stderr);
    assert!(perr.contains("error[TY202]: Undeclared variable 's'"), "{perr}");
    assert!(perr.contains("-->") && perr.contains("2 |     s = 0") && perr.contains("^ help:") && perr.contains("let s ="), "{perr}");
    assert!(perr.contains("7 | print(total(\"3\"))") && perr.contains("^^^"), "{perr}");
    assert!(perr.find("TY202").unwrap() < perr.find("TY204").unwrap(), "{perr}");

    for args in [
        vec!["check", "--format", "short", a_s],
        vec!["check", "--format=short", a_s],
        vec!["build", "--format", "short", a_s],
        vec!["run", "--format", "short", a_s],
    ]
    {
        let out = Command::new(TYTHON).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let lines: Vec<&str> = err.lines().collect();
        assert_eq!(lines.len(), 2, "{args:?}: {err}");
        assert!(lines[0].contains(":2:5: error[TY202] Undeclared variable 's'"), "{err}");
        assert!(lines[1].contains(":7:13: error[TY204] Argument type 'str' incompatible with 'list[int]'"), "{err}");
    }

    let bad_fmt = Command::new(TYTHON).args(["check", "--format", "nope", a_s]).output().unwrap();
    assert_eq!(bad_fmt.status.code(), Some(2));
}

#[test]
fn issue_268_tab_and_cjk_caret_alignment()
{
    let src_tab = "\ts = 0\n";
    let d_tab = Diagnostic { file: "t.typy".into(), line: 1, col: 2, end_line: 1, end_col: 3, code: "TY202".into(), message: "m".into(), severity: Severity::Error, hint: None };
    let r_tab = d_tab.format_pretty(Some(src_tab));
    assert!(r_tab.contains("1 |     s = 0\n  |     ^"), "{r_tab}");

    let src_cjk = "あ = \"bad\"\n";
    let d_cjk = Diagnostic { file: "j.typy".into(), line: 1, col: 5, end_line: 1, end_col: 10, code: "TY204".into(), message: "m".into(), severity: Severity::Error, hint: None };
    let r_cjk = d_cjk.format_pretty(Some(src_cjk));
    assert!(r_cjk.contains("1 | あ = \"bad\"\n  |      ^^^^^"), "{r_cjk}");
}
