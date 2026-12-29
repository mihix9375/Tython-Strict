//! Core Rust codegen E2E tests (`.py`, `.pyi`, `@boundary`, `ruff`, Python 3.12 execution).

use crate::common::{ruff_check, run_py_code, TempDir};
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::codegen::{emit_pyi, emit_python, get_standalone_runtime_source};

#[test]
fn test_emit_python_and_pyi_constructs_and_ruff()
{
    let src = concat!(
        "type UserId = int\ntype Bad = never\ntype AnyBox = unknown\n",
        "type User = {\"id\": int, \"name\"?: str}\n\n",
        "interface Greeter:\n    label: str\n    nick?: str\n",
        "    def greet(self, prefix: str) -> str:\n        ...\n\n",
        "@dataclass\nclass Person:\n    label: str\n    nick?: str\n",
        "    def greet(self, prefix: str) -> str:\n        return prefix + self.label\n\n",
        "const LIMIT: int = 10\nconst INFERRED = [1, 2, 3]\nlet count: int = 0\n\n",
        "def accept_shape(u: {\"id\": int, \"name\"?: str}, g: Greeter) -> int:\n    return u[\"id\"]\n\n",
        "def dup_shape(u: {\"id\": int, \"name\"?: str}) -> int:\n    return u[\"id\"]\n",
    );
    let res = check_source(src, "sample.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let py_code = emit_python(&res, true);
    assert!(py_code.contains("from dataclasses import dataclass"));
    assert!(py_code.contains("from typing import Final, Never, NotRequired, Protocol, TypedDict"));
    assert!(py_code.contains("class _TythonDict_1(TypedDict):") && !py_code.contains("_TythonDict_2"));
    assert!(py_code.contains("class User(TypedDict):") && py_code.contains("name: NotRequired[str]"));
    assert!(py_code.contains("type UserId = int") && py_code.contains("type Bad = Never"));
    assert!(py_code.contains("type AnyBox = object") && py_code.contains("class Greeter(Protocol):"));
    assert!(py_code.contains("nick: str | None\n") && py_code.contains("nick: str | None = None"));
    assert!(py_code.contains("LIMIT: Final[int] = 10") && py_code.contains("INFERRED: Final[list[int]] = [1, 2, 3]"));
    assert!(py_code.contains("count: int = 0"));

    let pyi_code = emit_pyi(&res);
    assert!(pyi_code.contains("LIMIT: Final[int]") && pyi_code.contains("count: int"));
    assert!(pyi_code.contains("class User(TypedDict):") && pyi_code.contains("class Greeter(Protocol):"));
    assert!(pyi_code.contains("def accept_shape(u: _TythonDict_1, g: Greeter) -> int: ..."));

    let tmp = TempDir::new("sample");
    ruff_check(&tmp.write("sample.py", &py_code));
    ruff_check(&tmp.write("sample.pyi", &pyi_code));
    run_py_code(&tmp.0, "import sample; p = sample.Person('ada'); assert p.nick is None; assert p.greet('hi ') == 'hi ada'", None);
}

#[test]
fn test_privacy_pyi_import_filter_and_match_case_execution()
{
    let tmp = TempDir::new("vis_match");
    tmp.write("deps.py", "type PubTag = str\ntype PrivOnly = int\ndef used_fn(x: int) -> int:\n    return x + 1\ndef unused_fn(x: int) -> int:\n    return x\n");
    tmp.write("deps.pyi", "type PubTag = str\ntype PrivOnly = int\ndef used_fn(x: int) -> int: ...\ndef unused_fn(x: int) -> int: ...\n");
    tmp.write("priv_mod.py", "X: int = 1\n");
    tmp.write("priv_mod.pyi", "X: int\n");
    let src = concat!(
        "import priv_mod\nfrom deps import PubTag, PrivOnly, used_fn, unused_fn\n",
        "private const SECRET: int = priv_mod.X\n",
        "private def _hidden(n: PrivOnly) -> int:\n    return unused_fn(n)\n",
        "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int}\n",
        "type Err = {\"kind\": Literal[\"err\"], \"msg\": PubTag}\n",
        "type Result = Ok | Err\n",
        "class Vault:\n    private secret_pin: int = 123\n    public label: str = 'v'\n",
        "    private def _read(self) -> int:\n        return self.secret_pin\n",
        "    def show(self) -> int:\n        return self._read()\n",
        "def describe(r: Result) -> str:\n",
        "    match r:\n        case {\"kind\": \"ok\", \"value\": v}:\n            return f\"ok:{used_fn(v)}\"\n",
        "        case {\"kind\": \"err\", \"msg\": m}:\n            return f\"err:{m}\"\n",
    );
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    let res = check_source_with_loader(src, "vis_match.typy", &mut loader);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let py_code = emit_python(&res, true);
    assert!(!py_code.contains("private ") && !py_code.contains("public ") && py_code.contains("match r:"));

    let pyi_code = emit_pyi(&res);
    assert!(!pyi_code.contains("SECRET") && !pyi_code.contains("_hidden"));
    assert!(!pyi_code.contains("secret_pin") && !pyi_code.contains("_read"));
    assert!(!pyi_code.contains("priv_mod") && !pyi_code.contains("PrivOnly") && !pyi_code.contains("unused_fn"));
    assert!(!pyi_code.contains("used_fn") && pyi_code.contains("from deps import PubTag"));
    assert!(pyi_code.contains("def show(self) -> int: ..."));

    ruff_check(&tmp.write("vm.py", &py_code));
    ruff_check(&tmp.write("vm.pyi", &pyi_code));
    run_py_code(&tmp.0, "import vm; assert vm.describe({'kind': 'ok', 'value': 41}) == 'ok:42'; assert vm.describe({'kind': 'err', 'msg': 'boom'}) == 'err:boom'", None);
}

#[test]
fn test_boundary_runtime_checks_and_wrapping_and_ruff()
{
    let src = concat!(
        "type Payload = {\"id\": int, \"tag\"?: str, \"meta\"?: {\"a\": int, \"b\": str, \"c\": float}}\n",
        "interface TagSource:\n    tag: str\n",
        "class Box:\n    tag: str\n    def __init__(self, tag: str) -> None:\n        self.tag = tag\n",
        "    @boundary\n    def add(self, n: int, raw: unknown, src: TagSource) -> int:\n",
        "        \"\"\"Add n.\"\"\"\n        return n + 1\n",
        "@boundary\ndef process(p: Payload, mode: Literal[\"fast\", \"safe\"], items: list[int]) -> int:\n",
        "    \"\"\"Process payload.\"\"\"\n    return p[\"id\"] + len(items)\n",
    );
    let res = check_source(src, "b.typy");
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let standalone = emit_python(&res, true);
    assert!(!standalone.contains("@boundary") && standalone.contains("def _tython_check("));
    assert!(standalone.find("'Process payload.'").unwrap() < standalone.find("'process(p)'").unwrap());
    for line in standalone.lines() { assert!(line.len() <= 100, "line > 100 chars: {line}"); }
    let non_standalone = emit_python(&res, false);
    assert!(non_standalone.contains("from tython_runtime import _tython_check"));

    let tmp = TempDir::new("boundary");
    ruff_check(&tmp.write("b_standalone.py", &standalone));
    ruff_check(&tmp.write("b_imp.py", &non_standalone));
    ruff_check(&tmp.write("tython_runtime.py", get_standalone_runtime_source()));

    let script = concat!(
        "import b_standalone as bs\nassert bs.process({'id': 5}, 'fast', [1, 2]) == 7\n",
        "box = bs.Box('ok')\nassert box.add(3, object(), box) == 4\n",
        "for bad in [({'id': True}, 'fast', [1]), ({}, 'fast', [1]), ({'id': 1}, 'slow', [1]), ({'id': 1}, 'fast', [False])]:\n",
        "    try:\n        bs.process(*bad)\n        raise AssertionError('expected TypeError')\n    except TypeError:\n        pass\n",
        "try:\n    box.add(True, 'any', box)\n    raise AssertionError('expected TypeError')\nexcept TypeError:\n    pass\n",
    );
    run_py_code(&tmp.0, script, None);
    run_py_code(&tmp.0, "import b_imp; assert b_imp.process({'id': 2}, 'safe', [9]) == 3", None);
}
