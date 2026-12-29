//! Core multi-module import, privacy, cycle, PYI priority, and site-packages tests (#58, #62, #115, #119–#120, #126, #139, #150).

use std::fs;
use std::process::Command;

use crate::common::{assert_ok_run, assert_ok_run_no_ruff, codes_named, find_python, run_tython_with_py, TempDir};
use tython::analysis::binder::bind_module;
use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;
use tython::analysis::pyi_loader::load_pyi_symbols;
use tython::analysis::scope::SymbolKind;
use tython::diagnostics::Severity;
use tython::syntax::parse_source;
use tython::types::typesys::TType;

#[test]
fn test_multimodule_imports_privacy_and_cycles()
{
    let tmp = TempDir::new("mods");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/sub.typy", "from ..helper import greet\ndef shout(s: str) -> str:\n    return greet(s)\n");
    tmp.write("helper.typy", "private const KEY: str = 'k'\nprivate class Hidden:\n    x: int\nclass User:\n    name: str\ndef greet(n: str) -> str:\n    return n\n");
    let main_str = tmp.0.join("main.typy").to_string_lossy().into_owned();
    let mut loader = ModuleLoader::new(&[]);
    let ok_res = bind_module(&parse_source("import helper\nfrom helper import User, greet\nfrom .pkg.sub import shout\ndef use(u: helper.User) -> str:\n    return u.name\n", &main_str).unwrap(), &main_str, &mut loader, None);
    assert!(ok_res.diagnostics.is_empty(), "{:?}", ok_res.diagnostics);
    assert_eq!(bind_module(&parse_source("from helper import KEY\n", &main_str).unwrap(), &main_str, &mut loader, None).diagnostics[0].code, "TY211");
    assert_eq!(bind_module(&parse_source("from helper import nope\n", &main_str).unwrap(), &main_str, &mut loader, None).diagnostics[0].code, "TY104");
    let r_mod_t = bind_module(&parse_source("import helper\ndef f(x: helper.Hidden, y: helper.Nope) -> None:\n    pass\n", &main_str).unwrap(), &main_str, &mut loader, None);
    assert_eq!(r_mod_t.diagnostics.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["TY211", "TY102"]);

    let cyc_a = tmp.write("cyc_a.typy", "from cyc_b import b\ndef a() -> int:\n    return 1\n");
    tmp.write("cyc_b.typy", "from cyc_a import a\ndef b() -> int:\n    return 2\n");
    let ca_str = cyc_a.to_string_lossy().into_owned();
    assert!(bind_module(&parse_source(&fs::read_to_string(&cyc_a).unwrap(), &ca_str).unwrap(), &ca_str, &mut loader, None).diagnostics.iter().any(|d| d.code == "TY103"));
}

#[test]
fn test_pyi_stub_loading_and_typy_priority()
{
    let tmp = TempDir::new("pyi");
    let stub = tmp.write("extlib.pyi", "from typing import Final, NotRequired, Protocol, TypedDict\nVERSION: Final[int]\ntype UserId = int\nclass Config(TypedDict):\n    host: str\n    port: NotRequired[int]\nclass Greeter(Protocol):\n    def greet(self, name: str) -> str: ...\ndef add(a: int, b: int = ...) -> int: ...\n");
    let (syms, env, diags) = load_pyi_symbols(&stub);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!((syms["VERSION"].kind, syms["VERSION"].ty.clone()), (SymbolKind::Const, TType::int()));
    assert_eq!(env["UserId"], TType::int());
    let TType::TypedDict(cfg) = &env["Config"] else { panic!("expected TypedDict"); };
    assert_eq!((cfg.fields[0].required, cfg.fields[1].required), (true, false));
    assert!(matches!(env["Greeter"], TType::Interface(_)) && matches!(syms["add"].ty, TType::Func(_)));

    tmp.write("mod.pyi", "def val() -> str: ...\n");
    tmp.write("mod.typy", "def val() -> int:\n    return 7\n");
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    let res = bind_module(&parse_source("from mod import val\n", "<test>").unwrap(), "<test>", &mut loader, None);
    let TType::Func(fn_t) = &res.scopes.lookup(res.root_scope, "val").unwrap().ty else { panic!("expected func"); };
    assert_eq!(*fn_t.ret, TType::int());
}

#[test]
fn test_multimodule_typy_imports_checking_and_pyi_stubs()
{
    let tmp = TempDir::new("mods_chk");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/sub.typy", "from ..helper import greet\ndef shout(s: str) -> str:\n    return greet(s)\n");
    tmp.write("helper.typy", "private const KEY: str = 's'\nprivate class Hidden:\n    x: int = 1\nclass User:\n    name: str\n    def __init__(self, name: str) -> None:\n        self.name = name\ndef greet(name: str) -> str:\n    return f'hi {name}'\n");
    let main_str = tmp.0.join("main.typy").to_string_lossy().into_owned();
    assert!(codes_named("import helper\nfrom helper import User, greet\nfrom .pkg.sub import shout\nu1: User = User('Ada')\nu2: helper.User = helper.User('Bob')\nmsg: str = greet(u1.name) + helper.greet(u2.name) + shout('x')\n", &main_str).is_empty());
    assert_eq!(codes_named("from helper import KEY\n", &main_str), vec!["TY211"]);
    assert_eq!(codes_named("from helper import Hidden\n", &main_str), vec!["TY211"]);
    assert_eq!(codes_named("from helper import missing\n", &main_str), vec!["TY104"]);
    assert_eq!(codes_named("import helper\nx: str = helper.KEY\n", &main_str), vec!["TY211"]);
    assert_eq!(codes_named("import helper\nx: helper.Hidden\n", &main_str), vec!["TY211"]);
    assert_eq!(codes_named("import helper\nx: int = helper.nope\n", &main_str), vec!["TY204"]);
    assert_eq!(codes_named("import helper\nx: helper.Nope\n", &main_str), vec!["TY102"]);

    tmp.write("bad_dep.typy", "def broken() -> int:\n    return 'not_int'\n");
    assert_eq!(codes_named("from bad_dep import broken\n", &main_str), vec!["TY204"]);
    tmp.write("cyc_a.typy", "from cyc_b import b\nconst a: int = 1\n");
    tmp.write("cyc_b.typy", "from cyc_a import a\nconst b: int = 2\n");
    let cyc_src = fs::read_to_string(tmp.0.join("cyc_a.typy")).unwrap();
    assert!(codes_named(&cyc_src, &tmp.0.join("cyc_a.typy").to_string_lossy()).contains(&"TY103".to_string()));

    tmp.write("extlib.pyi", "from typing import Final, NotRequired, Protocol, TypedDict\nVERSION: Final[int]\ntype UserId = int\nclass Config(TypedDict):\n    host: str\n    port: NotRequired[int]\nclass Greeter(Protocol):\n    def greet(self, name: str) -> str: ...\nclass Client:\n    host: str\n    def __init__(self, host: str) -> None: ...\n    def greet(self, name: str) -> str: ...\ndef add(a: int, b: int = ...) -> int: ...\n");
    let app_str = tmp.0.join("app.typy").to_string_lossy().into_owned();
    assert!(codes_named("from extlib import Client, Config, Greeter, VERSION, UserId, add\nuid: UserId = VERSION\ncfg: Config = {'host': 'localhost'}\nc: Client = Client('localhost')\ng: Greeter = c\nres: int = add(uid) + len(g.greet(cfg['host']))\n", &app_str).is_empty());
    assert_eq!(codes_named("from extlib import add\nx: str = add('bad')\n", &app_str), vec!["TY204", "TY204"]);
    tmp.write("mod.pyi", "def val() -> str: ...\n");
    tmp.write("mod.typy", "def val() -> int:\n    return 7\n");
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    assert!(check_source_with_loader("from mod import val\nx: int = val()\n", "<test>", &mut loader).diagnostics.is_empty());
}

#[test]
fn test_issue_58_62_115_119_120_126_139_150_stdlib_and_rel_imports()
{
    assert_ok_run("iss58", "import math\nprint(int(math.sqrt(9.0)))\n", &["3"]);
    assert_ok_run_no_ruff("iss115", "import threading\nconst lk = threading.Lock()\nlk.acquire()\nlk.release()\nprint(\"ok\")\n", &["ok"]);

    let tmp = TempDir::new("iss_mods");
    let main_p = tmp.0.join("repro.typy");
    let mut loader = ModuleLoader::default();
    assert!(check_source_with_loader("from .nosuch import zz\n", main_p.to_str().unwrap(), &mut loader).diagnostics.iter().any(|d| d.code == "TY104"));

    tmp.write("helper.typy", "def greet() -> str:\n    return \"hi\"\n");
    let rel_p = tmp.write("main.typy", "from .helper import greet\nprint(greet())\n");
    let out = Command::new(env!("CARGO_BIN_EXE_tython")).args(["run", rel_p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("hi"), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let warn_res = check_source("import nosuchmod_tython_test_120\n", "w120.typy");
    assert!(warn_res.diagnostics.iter().any(|d| d.code == "TY104" && d.severity == Severity::Warning));
    assert!(warn_res.diagnostics.iter().all(|d| d.severity != Severity::Error));
    let wp = tmp.write("w120.typy", "import nosuchmod_tython_test_120\n");
    let wout = Command::new(env!("CARGO_BIN_EXE_tython")).args(["check", wp.to_str().unwrap()]).output().unwrap();
    assert!(wout.status.success(), "stderr: {}", String::from_utf8_lossy(&wout.stderr));

    let t126 = TempDir::new("iss126");
    t126.write("pkg/__init__.typy", "");
    t126.write("pkg/helper.typy", "def bar() -> int:\n    return 1\n");
    t126.write("pkg/sub/deep.typy", "from ..helper import bar\ndef baz() -> int:\n    return bar() + 1\n");
    let top = t126.write("top.typy", "from pkg.helper import bar\nfrom pkg.sub.deep import baz\nprint(bar(), baz())\n");
    let o126 = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["run", top.to_str().unwrap()], &t126.0, None);
    assert!(o126.status.success() && String::from_utf8_lossy(&o126.stdout).trim() == "1 2", "stderr: {}", String::from_utf8_lossy(&o126.stderr));

    let py = find_python();
    if Command::new(&py.0).args(&py.1).args(["-c", "import typing_extensions"]).output().is_ok_and(|o| o.status.success())
    {
        let f = tmp.write("repro139.typy", "import typing_extensions\nprint(1)\n");
        let o139 = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["check", f.to_str().unwrap()], &tmp.0, None);
        assert!(o139.status.success() && !String::from_utf8_lossy(&o139.stderr).contains("TY104"));
    }

    let t150 = TempDir::new("iss150");
    t150.write("other.typy", "def f() -> int:\n    return 5\n");
    let m150 = t150.write("main3.typy", "from .other import f\nimport other\nprint(other.f() == f())\n");
    let o150 = run_tython_with_py(env!("CARGO_BIN_EXE_tython"), &["run", m150.to_str().unwrap()], &t150.0, None);
    assert!(o150.status.success() && String::from_utf8_lossy(&o150.stdout).trim() == "True");
}
