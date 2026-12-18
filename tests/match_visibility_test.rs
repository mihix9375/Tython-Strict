//! Integration tests for match/case exhaustiveness, visibility, modules, .pyi stubs, and union literals.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tython::analysis::checker::{check_source, check_source_with_loader};
use tython::analysis::module_loader::ModuleLoader;

struct TempDir(PathBuf);
impl TempDir
{
    fn new(tag: &str) -> Self
    {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tython_r2b_{tag}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, rel: &str, content: &str) -> PathBuf
    {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(&p, content).unwrap();
        p
    }
}
impl Drop for TempDir
{
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn codes(src: &str, filename: &str) -> Vec<String>
{
    check_source(src, filename).diagnostics.into_iter().map(|d| d.code).collect()
}

#[test]
fn test_tagged_union_exhaustiveness_and_binding()
{
    let base = concat!(
        "type Ok = {\"kind\": Literal[\"ok\"], \"value\": int, \"note\"?: str}\n",
        "type Err = {\"kind\": Literal[\"err\"], \"msg\": str}\n",
        "type Result = Ok | Err\n",
    );
    let good = format!(
        "{base}def render(r: Result) -> str:\n    match r:\n        \
         case {{\"kind\": \"ok\", \"value\": v, \"note\": _}}:\n            \
         const n: str = r[\"note\"]\n            return f\"{{v}}:{{n}}\"\n        \
         case {{\"kind\": \"ok\", \"value\": v}}:\n            return str(v)\n        \
         case {{\"kind\": \"err\", \"msg\": m}}:\n            return m\n"
    );
    let res_ok = check_source(&good, "ok_match.typy");
    assert!(res_ok.diagnostics.is_empty(), "{:?}", res_ok.diagnostics);
    assert!(!res_ok.exhausted_matches.is_empty());

    let missing_err = format!(
        "{base}def render(r: Result) -> str:\n    match r:\n        \
         case {{\"kind\": \"ok\", \"value\": v}}:\n            return str(v)\n    return \"fallback\"\n"
    );
    let res = check_source(&missing_err, "miss.typy");
    assert_eq!(res.diagnostics.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["TY210"]);
    assert!(res.diagnostics[0].message.contains("Err"));
}

#[test]
fn test_bool_literal_optional_class_guarded_and_seq_match()
{
    let bool_ok = "def label(b: bool) -> str:\n    match b:\n        case True:\n            return \"yes\"\n        case False:\n            return \"no\"\n";
    assert!(codes(bool_ok, "b.typy").is_empty());
    let bool_miss = "def label(b: bool) -> str:\n    match b:\n        case True:\n            return \"yes\"\n    return \"no\"\n";
    assert_eq!(codes(bool_miss, "bm.typy"), vec!["TY210"]);

    let lit_ok = "type Dir = Literal[\"n\"] | Literal[\"s\"] | Literal[\"e\"]\ndef step(d: Dir) -> int:\n    match d:\n        case \"n\" | \"s\":\n            return 1\n        case \"e\":\n            return 2\n";
    assert!(codes(lit_ok, "lit.typy").is_empty());

    let cls_ok = concat!(
        "class Box:\n    val: int\n    def __init__(self, v: int):\n        self.val = v\n",
        "def inspect_val(x: int | str | Box | None) -> int:\n    match x:\n",
        "        case None:\n            return 0\n",
        "        case int() as n:\n            return n + 1\n",
        "        case str():\n            return len(x)\n",
        "        case Box(val=v):\n            return v\n",
    );
    assert!(codes(cls_ok, "cls.typy").is_empty());

    let guarded = "def f(b: bool, flag: bool) -> int:\n    match b:\n        case True if flag:\n            return 1\n        case False:\n            return 0\n    return -1\n";
    assert_eq!(codes(guarded, "g.typy"), vec!["TY210"]);

    let non_ret = "def f(b: bool) -> int:\n    match b:\n        case True:\n            const x = 1\n        case False:\n            return 0\n";
    assert_eq!(codes(non_ret, "nr.typy"), vec!["TY208"]);

    let seq_ok = "def pair_sum(p: tuple[int, int]) -> int:\n    match p:\n        case [a, b]:\n            return a + b\n";
    assert!(codes(seq_ok, "seq.typy").is_empty());
}

#[test]
fn test_discriminated_union_literal_argument()
{
    let src = concat!(
        "type Ok = {'kind': Literal['ok'], 'value': int}\n",
        "type Err = {'kind': Literal['err'], 'msg': str}\n",
        "type Result = Ok | Err\n",
        "def handle(r: Result) -> str:\n    match r:\n",
        "        case {'kind': 'ok', 'value': v}:\n            return str(v)\n",
        "        case {'kind': 'err', 'msg': m}:\n            return m\n",
        "const a = handle({'kind': 'ok', 'value': 99})\n",
        "const b: Result = {'kind': 'err', 'msg': 'fail'}\n",
    );
    assert!(codes(src, "union_lit.typy").is_empty());
    let bad = format!("{src}const c = handle({{'kind': 'ok', 'value': 'wrong'}})\n");
    assert_eq!(codes(&bad, "union_lit_bad.typy"), vec!["TY204"]);
}

#[test]
fn test_class_privacy_and_interface_exclusion()
{
    let src = concat!(
        "interface HasSecret:\n    secret: int\n    def reveal(self) -> int:\n        ...\n",
        "class Vault:\n    private secret: int = 10\n    public label: str = 'v'\n",
        "    private def _read(self) -> int:\n        return self.secret\n",
        "    def reveal(self) -> int:\n        self.secret = self.secret + 1\n        return self._read()\n",
        "v: Vault = Vault()\nok: int = v.reveal()\n",
    );
    assert!(codes(src, "priv.typy").is_empty());
    assert_eq!(codes(&format!("{src}bad1: int = v.secret\n"), "p1.typy"), vec!["TY211"]);
    assert_eq!(codes(&format!("{src}bad2: int = v._read()\n"), "p2.typy"), vec!["TY211"]);
    assert_eq!(codes(&format!("{src}v.secret = 99\n"), "p3.typy"), vec!["TY211"]);
    assert_eq!(codes(&format!("{src}hs: HasSecret = v\n"), "p4.typy"), vec!["TY204"]);

    let priv_init = "class Secret:\n    private def __init__(self):\n        pass\nconst s = Secret()\n";
    assert_eq!(codes(priv_init, "pi.typy"), vec!["TY211"]);
}

#[test]
fn test_multimodule_typy_imports_checking_and_pyi_stubs()
{
    let tmp = TempDir::new("mods");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/sub.typy", "from ..helper import greet\ndef shout(s: str) -> str:\n    return greet(s)\n");
    tmp.write(
        "helper.typy",
        "private const KEY: str = 's'\nprivate class Hidden:\n    x: int = 1\n\
         class User:\n    name: str\n    def __init__(self, name: str) -> None:\n        self.name = name\n\
         def greet(name: str) -> str:\n    return f'hi {name}'\n",
    );
    let main_str = tmp.0.join("main.typy").to_string_lossy().into_owned();
    let ok_src = concat!(
        "import helper\nfrom helper import User, greet\nfrom .pkg.sub import shout\n",
        "u1: User = User('Ada')\nu2: helper.User = helper.User('Bob')\n",
        "msg: str = greet(u1.name) + helper.greet(u2.name) + shout('x')\n",
    );
    assert!(codes(ok_src, &main_str).is_empty());
    assert_eq!(codes("from helper import KEY\n", &main_str), vec!["TY211"]);
    assert_eq!(codes("from helper import Hidden\n", &main_str), vec!["TY211"]);
    assert_eq!(codes("from helper import missing\n", &main_str), vec!["TY104"]);
    assert_eq!(codes("import helper\nx: str = helper.KEY\n", &main_str), vec!["TY211"]);
    assert_eq!(codes("import helper\nx: helper.Hidden\n", &main_str), vec!["TY211"]);
    assert_eq!(codes("import helper\nx: int = helper.nope\n", &main_str), vec!["TY204"]);
    assert_eq!(codes("import helper\nx: helper.Nope\n", &main_str), vec!["TY102"]);

    tmp.write("bad_dep.typy", "def broken() -> int:\n    return 'not_int'\n");
    assert_eq!(codes("from bad_dep import broken\n", &main_str), vec!["TY204"]);

    tmp.write("cyc_a.typy", "from cyc_b import b\nconst a: int = 1\n");
    tmp.write("cyc_b.typy", "from cyc_a import a\nconst b: int = 2\n");
    let cyc_src = fs::read_to_string(tmp.0.join("cyc_a.typy")).unwrap();
    assert!(codes(&cyc_src, &tmp.0.join("cyc_a.typy").to_string_lossy()).contains(&"TY103".to_string()));

    tmp.write(
        "extlib.pyi",
        "from typing import Final, NotRequired, Protocol, TypedDict\nVERSION: Final[int]\n\
         type UserId = int\nclass Config(TypedDict):\n    host: str\n    port: NotRequired[int]\n\
         class Greeter(Protocol):\n    def greet(self, name: str) -> str: ...\n\
         class Client:\n    host: str\n    def __init__(self, host: str) -> None: ...\n    \
         def greet(self, name: str) -> str: ...\n\
         def add(a: int, b: int = ...) -> int: ...\n",
    );
    let app_str = tmp.0.join("app.typy").to_string_lossy().into_owned();
    let pyi_ok = concat!(
        "from extlib import Client, Config, Greeter, VERSION, UserId, add\n",
        "uid: UserId = VERSION\ncfg: Config = {'host': 'localhost'}\n",
        "c: Client = Client('localhost')\ng: Greeter = c\n",
        "res: int = add(uid) + len(g.greet(cfg['host']))\n",
    );
    assert!(codes(pyi_ok, &app_str).is_empty());
    assert_eq!(codes("from extlib import add\nx: str = add('bad')\n", &app_str), vec!["TY204", "TY204"]);

    tmp.write("mod.pyi", "def val() -> str: ...\n");
    tmp.write("mod.typy", "def val() -> int:\n    return 7\n");
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    assert!(check_source_with_loader("from mod import val\nx: int = val()\n", "<test>", &mut loader).diagnostics.is_empty());
}
