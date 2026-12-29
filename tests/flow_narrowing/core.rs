//! Core narrowing, unknown isolation, strict-None, `block_terminates`, and early flow regressions.

use std::collections::{HashMap, HashSet};

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes, err_codes};
use tython::analysis::narrowing::{block_terminates, combine_facts, drop_var_facts, extract_narrowing, filter_type};
use tython::syntax::ast::{ExprKind, StmtKind};
use tython::syntax::parse_source;
use tython::types::typesys::{make_union, LiteralVal, TType};

#[test]
fn test_narrowing_and_block_terminates()
{
    let env = HashMap::new();
    let opt_str = make_union(vec![TType::str(), TType::none()]);
    let str_or_int = make_union(vec![TType::str(), TType::int()]);
    let lookup = |name: &str| match name
    {
        "x" => Some(opt_str.clone()), "y" => Some(str_or_int.clone()),
        "flag" => Some(TType::bool()), _ => None,
    };
    let resolve_cls = |e: &tython::syntax::ast::Expr| match &e.kind { ExprKind::Name(n) if n == "int" => Some(TType::int()), _ => None };
    assert_eq!(filter_type(&TType::bool(), &TType::Literal(LiteralVal::Bool(true)), &env, false), TType::Literal(LiteralVal::Bool(false)));

    let m = parse_source("if x is not None:\n    pass\nif isinstance(y, int):\n    pass\nif 'k' in d:\n    pass\nif flag == True:\n    pass\n", "nar.typy").unwrap();
    let StmtKind::If { test: t_none, .. } = &m.body[0].kind else { unreachable!(); };
    let (tf, ef) = extract_narrowing(t_none, &lookup, &resolve_cls, &env);
    assert_eq!((tf.var_type("x"), ef.var_type("x")), (Some(&TType::str()), Some(&TType::none())));
    let StmtKind::If { test: t_isa, .. } = &m.body[1].kind else { unreachable!(); };
    let (tf2, ef2) = extract_narrowing(t_isa, &lookup, &resolve_cls, &env);
    assert_eq!((tf2.var_type("y"), ef2.var_type("y")), (Some(&TType::int()), Some(&TType::str())));
    let StmtKind::If { test: t_in, .. } = &m.body[2].kind else { unreachable!(); };
    let (tf3, _) = extract_narrowing(t_in, &lookup, &resolve_cls, &env);
    let combined = combine_facts(&tf, &tf3);
    assert!(combined.has_dict_key("d", "lit:str:\"k\"") && !drop_var_facts(&combined, "d").has_dict("d"));
    let StmtKind::If { test: t_bool, .. } = &m.body[3].kind else { unreachable!(); };
    let (tb, eb) = extract_narrowing(t_bool, &lookup, &resolve_cls, &env);
    assert_eq!((tb.var_type("flag"), eb.var_type("flag")), (Some(&TType::Literal(LiteralVal::Bool(true))), Some(&TType::Literal(LiteralVal::Bool(false)))));

    let term = parse_source("if c:\n    return 1\nelse:\n    raise ValueError()\n", "t.typy").unwrap();
    assert!(block_terminates(&term.body, &HashSet::new()));
    assert!(!block_terminates(&parse_source("if c:\n    return 1\n", "nt.typy").unwrap().body, &HashSet::new()));
    assert!(block_terminates(&parse_source("try:\n    return 1\nexcept Exception:\n    return 2\n", "tr.typy").unwrap().body, &HashSet::new()));
    let m_ast = parse_source("match v:\n    case 1:\n        return 1\n", "m.typy").unwrap();
    assert!(block_terminates(&m_ast.body, &HashSet::from([m_ast.body[0].id])));
    let m_bool = parse_source("if x is not None and isinstance(y, int):\n    pass\n", "mb.typy").unwrap();
    let StmtKind::If { test: t_and, .. } = &m_bool.body[0].kind else { unreachable!(); };
    let (tand, _) = extract_narrowing(t_and, &lookup, &resolve_cls, &env);
    assert_eq!((tand.var_type("x"), tand.var_type("y")), (Some(&TType::str()), Some(&TType::int())));
}

#[test]
fn test_unknown_isolation_and_strict_none_narrowing()
{
    assert_eq!(err_codes("def f(x: unknown) -> int:\n    return x + 1\n"), vec!["TY205"]);
    assert_eq!(err_codes("def f(x: unknown) -> unknown:\n    return x.foo\n"), vec!["TY205"]);
    assert!(err_codes("from ext import load\ndef parse(raw: unknown) -> int:\n    if isinstance(raw, int):\n        return raw + 1\n    if isinstance(raw, str):\n        return len(raw)\n    return 0\n").is_empty());
    assert_eq!(err_codes("from ext import load\nconst x = load()\n"), vec!["TY205"]);
    assert_eq!(err_codes("def f(s: str | None) -> int:\n    return len(s)\n"), vec!["TY206"]);
    assert_eq!(err_codes("def f(x: int | None) -> int:\n    return x + 1\n"), vec!["TY206"]);
    assert!(err_codes("def f(s: str | None) -> int:\n    if s is not None:\n        return len(s)\n    return 0\n").is_empty());
    assert!(err_codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    return x + 1\n").is_empty());
    assert!(err_codes("def handle(mode: Literal[\"a\", \"b\"] | int) -> int:\n    if mode == \"a\":\n        const s: Literal[\"a\"] = mode\n        return len(s)\n    if isinstance(mode, int):\n        return mode + 1\n    const b: Literal[\"b\"] = mode\n    return len(b)\n").is_empty());
}

#[test]
fn int_then_float_narrowing_preserves_soundness()
{
    let seq = "type Val = int | float | str | bool | None\ndef tag(v: Val) -> str:\n    if v is None:\n        return \"none\"\n    if isinstance(v, bool):\n        return \"bool\"\n    if isinstance(v, int):\n        return \"int\"\n    if isinstance(v, float):\n        return \"float\"\n    return v.upper()\nprint(tag(None), tag(True), tag(1), tag(1.5), tag(\"ok\"))\n";
    assert_ok_run_no_ruff("dogfood_narrow", seq, &["none bool int float OK"]);
    assert_ok_run_no_ruff("dogfood_narrow_and", "def f(v: int | float | str) -> str:\n    if not isinstance(v, int) and not isinstance(v, float):\n        return v.upper()\n    return \"num\"\nprint(f(\"ab\"), f(1), f(2.0))\n", &["AB num num"]);
    assert!(!err_codes("def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n").is_empty());
    assert!(!err_codes("def f(v: int | float | str) -> str:\n    if isinstance(v, int):\n        return \"i\"\n    v = 1\n    if isinstance(v, float):\n        return \"f\"\n    return v.upper()\n").is_empty());
    assert!(!err_codes("let gv: int | float | str = \"a\"\ndef set_int() -> None:\n    gv = 1\ndef f() -> str:\n    if isinstance(gv, int):\n        return \"i\"\n    set_int()\n    if isinstance(gv, float):\n        return \"f\"\n    return gv.upper()\n").is_empty());
}

#[test]
fn test_issue_01_09_19_22_23_24_25_30_32_34()
{
    assert_ok_run("iss01", "const MAX: int = 10\nlet count: int = 0\nlet total: int = 5\ndef inc() -> int:\n    count += 1\n    total = total + count\n    return total\ndef outer() -> int:\n    let n: int = 1\n    def inner() -> int:\n        n += 2\n        return n\n    return inner()\nprint(inc(), outer(), MAX)\n", &["6 3 10"]);
    assert_eq!(codes("def f(x: bool | str) -> int:\n    if isinstance(x, int):\n        return x\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("def g(r: int) -> bool:\n    return isinstance(r, bool)\n"), vec!["TY204"]);
    assert_ok_run("iss09", "def f(x: unknown) -> int:\n    if isinstance(x, int):\n        return x\n    return 0\nlet r: int = f(True)\nlet n: int = f(5)\nprint(r, n)\n", &["0 5"]);
    assert_ok_run("iss19", "def f1(x: int | None) -> int:\n    if x is None:\n        x = 0\n    return x\ndef f2() -> int:\n    let x: int | None = None\n    x = 5\n    return x\ndef f3(x: int | None) -> int:\n    while x is None:\n        x = 7\n    return x\nprint(f1(None), f2(), f3(None))\n", &["0 5 7"]);
    assert_eq!(codes("def f(x: int | None, xs: list[int]) -> int:\n    for i in xs:\n        if x is None:\n            continue\n    return x + 1\n"), vec!["TY206"]);
    assert_eq!(codes("def f(x: int | None) -> int:\n    try:\n        if x is None:\n            raise ValueError(\"a\")\n    except ValueError:\n        pass\n    return x + 1\n"), vec!["TY206"]);
    assert_eq!(codes("def f(d: dict[str, int], xs: list[int]) -> int:\n    for i in xs:\n        d[\"k\"] = i\n    return d[\"k\"]\n"), vec!["TY207"]);
    assert!(codes("def f(x: int | None) -> int:\n    let total: int = 0\n    let i: int = 0\n    if x is None:\n        return 0\n    while i < 2:\n        total += x\n        x = None\n        i += 1\n    return total\n").contains(&"TY206".to_string()));
    assert_eq!(codes("def f(x: int | None, xs: list[int]) -> int:\n    if x is None:\n        return 0\n    if len(xs) > 0:\n        for i in xs:\n            x = None\n    return x + 1\n"), vec!["TY206"]);
    assert_eq!(codes("def g() -> tuple[None, int]:\n    return (None, 1)\ndef f(x: int | None, b: bool) -> int:\n    let y: int = 0\n    if x is None:\n        return 0\n    if b:\n        x, y = g()\n    return x + 1\n"), vec!["TY206"]);
    assert_eq!(codes("def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    const ys: list[int | None] = [None]\n    for x in ys:\n        pass\n    return x + 1\n"), vec!["TY206"]);
    assert_eq!(codes("def f(x: int | None, b: bool) -> int:\n    if x is None:\n        return 0\n    if b:\n        x = None\n    else:\n        return 1\n    return x + 1\n"), vec!["TY206"]);
    assert!(!codes("def f(x: float | str) -> str:\n    if isinstance(x, float):\n        return \"f\"\n    return x.upper()\n").is_empty());
    assert_eq!(codes("def f(x: float) -> str:\n    match x:\n        case float():\n            return \"f\"\n    return \"i\"\n"), vec!["TY210"]);
    assert_eq!(codes("let x: int\nprint(x + 1)\n"), vec!["TY202"]);
    assert_eq!(codes("def f(b: bool) -> int:\n    if b:\n        let y: int = 1\n    return y\n"), vec!["TY202"]);
    assert_eq!(codes("for i in range(0):\n    pass\nprint(i)\n"), vec!["TY202"]);
    assert_eq!(codes("type P = {\"x\": int}\ndef f(x: unknown) -> int:\n    if isinstance(x, P):\n        return 1\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("interface G:\n    def g(self) -> int:\n        ...\ndef f(x: unknown) -> int:\n    if isinstance(x, G):\n        return 1\n    return 0\n"), vec!["TY204"]);
    assert_eq!(codes("type U = int\ndef f(x: unknown) -> int:\n    if isinstance(x, U):\n        return 1\n    return 0\n"), vec!["TY204"]);
}

#[test]
fn test_issue_51_52_53_66_73_78_81_100_101_105_106()
{
    assert_ok_run("iss51", "const d: dict[str, int] = {\"a\": 4}\nfor k in d:\n    print(d[k])\n", &["4"]);
    assert_ok_run("iss52", "def f() -> int:\n    while True:\n        return 9\nprint(f())\n", &["9"]);
    assert_ok_run("iss53", "def f(b: bool) -> int:\n    if b:\n        const y: int = 1\n        return y\n    else:\n        const y: int = 2\n        return y\nprint(f(True), f(False))\n", &["1 2"]);
    assert!(codes("def f() -> int:\n    let e: int = 1\n    try:\n        raise ValueError(\"x\")\n    except ValueError as e:\n        pass\n    return e\n").contains(&"TY202".to_string()));
    assert_ok_run_no_ruff("iss73", "class CM:\n    def __enter__(self) -> str:\n        return \"ok\"\n    def __exit__(self, a: object, b: object, c: object) -> None:\n        pass\ndef f() -> str:\n    let x: int | str = 1\n    if isinstance(x, int):\n        with CM() as x:\n            return x\n    return \"\"\nprint(f())\n", &["ok"]);
    assert!(codes("let d: dict[str, int] = {\"a\": 1}\nif \"a\" in d:\n    while d.pop(\"a\", 0) > 10:\n        pass\n    print(d[\"a\"])\n").contains(&"TY207".to_string()));
    assert!(codes("def f() -> int:\n    let x: int = 1\n    try:\n        pass\n    finally:\n        del x\n    return x\n").contains(&"TY202".to_string()));
    assert_ok_run("iss100", "def f(x: int | None) -> int:\n    if x is None:\n        return 0\n    for i in [1, 2]:\n        x = i\n    return x\nprint(f(5))\n", &["2"]);
    assert_ok_run("iss101", "def f(x: float | str) -> str:\n    if isinstance(x, (int, float)):\n        return str(x)\n    return x.upper()\nprint(f(\"ab\"))\n", &["AB"]);
    assert!(codes("type U = {\"id\": int}\nconst u: U = {\"id\": 1}\ndel u[\"id\"]\nprint(u[\"id\"])\n").contains(&"TY207".to_string()));
    assert!(codes("def drop(m: dict[str, int]) -> None:\n    m.pop(\"k\", 0)\nconst d: dict[str, int] = {\"k\": 1}\nif \"k\" in d:\n    drop(d)\n    print(d[\"k\"])\n").contains(&"TY207".to_string()));
}
