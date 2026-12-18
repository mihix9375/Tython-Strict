//! Integration tests for Tython binder, module/PYI loader, and control-flow narrowing.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tython::analysis::binder::bind_module;
use tython::analysis::module_loader::ModuleLoader;
use tython::analysis::narrowing::{block_terminates, combine_facts, drop_var_facts, extract_narrowing, filter_type};
use tython::analysis::pyi_loader::load_pyi_symbols;
use tython::analysis::scope::SymbolKind;
use tython::analysis::type_subst::{collect_class_members, find_private_owner};
use tython::syntax::ast::{ExprKind, StmtKind};
use tython::syntax::parse_source;
use tython::types::typesys::{make_union, LiteralVal, TType};

struct TempDir(PathBuf);
impl TempDir
{
    fn new(tag: &str) -> Self
    {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tython_r2a_{tag}_{}_{}", std::process::id(), nanos));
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

#[test]
fn test_bind_forward_recursive_and_duplicates()
{
    let src = concat!(
        "type NodeList = list[Node]\n",
        "interface Linkable:\n    def next_node(self) -> Node | None:\n        ...\n",
        "class Node:\n    val: int\n    next: Node | None\n",
        "    private secret: str\n",
        "    def __init__(self, val: int) -> None:\n        self.val = val\n",
        "def make() -> Node:\n    return Node(1)\n",
        "def make() -> int:\n    return 2\n",
        "bad: MissingType = 1\n",
        "def broken(x: MissingArg) -> None:\n    pass\n",
    );
    let m = parse_source(src, "fwd.typy").unwrap();
    let mut loader = ModuleLoader::new(&[]);
    let res = bind_module(&m, "fwd.typy", &mut loader, None);
    let codes: Vec<&str> = res.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, vec!["TY101", "TY102"]);
    assert!(matches!(res.type_env.get("NodeList"), Some(TType::List(_))));
    assert!(matches!(res.type_env.get("Linkable"), Some(TType::Interface(_))));

    let node_ty = res.type_env.get("Node").unwrap();
    assert_eq!(find_private_owner(node_ty, "secret", &res.type_env).as_deref(), Some("Node"));
    assert_eq!(find_private_owner(node_ty, "val", &res.type_env), None);
    let (attrs, methods) = collect_class_members(node_ty, &res.type_env);
    assert!(attrs.contains_key("val") && methods.contains_key("__init__"));
}

#[test]
fn test_multimodule_imports_privacy_and_cycles()
{
    let tmp = TempDir::new("mods");
    tmp.write("pkg/__init__.typy", "");
    tmp.write("pkg/sub.typy", "from ..helper import greet\ndef shout(s: str) -> str:\n    return greet(s)\n");
    tmp.write(
        "helper.typy",
        "private const KEY: str = 'k'\nprivate class Hidden:\n    x: int\n\
         class User:\n    name: str\ndef greet(n: str) -> str:\n    return n\n",
    );
    let main_p = tmp.0.join("main.typy");
    let main_str = main_p.to_string_lossy().into_owned();

    let ok_src = "import helper\nfrom helper import User, greet\nfrom .pkg.sub import shout\n\
                  def use(u: helper.User) -> str:\n    return u.name\n";
    let mut loader = ModuleLoader::new(&[]);
    let ok_res = bind_module(&parse_source(ok_src, &main_str).unwrap(), &main_str, &mut loader, None);
    assert!(ok_res.diagnostics.is_empty(), "{:?}", ok_res.diagnostics);

    let r_priv = bind_module(&parse_source("from helper import KEY\n", &main_str).unwrap(), &main_str, &mut loader, None);
    assert_eq!(r_priv.diagnostics[0].code, "TY211");
    let r_miss = bind_module(&parse_source("from helper import nope\n", &main_str).unwrap(), &main_str, &mut loader, None);
    assert_eq!(r_miss.diagnostics[0].code, "TY104");
    let bad_mod_t = parse_source("import helper\ndef f(x: helper.Hidden, y: helper.Nope) -> None:\n    pass\n", &main_str).unwrap();
    let r_mod_t = bind_module(&bad_mod_t, &main_str, &mut loader, None);
    let mod_codes: Vec<&str> = r_mod_t.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(mod_codes, vec!["TY211", "TY102"]);

    let cyc_a = tmp.write("cyc_a.typy", "from cyc_b import b\ndef a() -> int:\n    return 1\n");
    tmp.write("cyc_b.typy", "from cyc_a import a\ndef b() -> int:\n    return 2\n");
    let ca_str = cyc_a.to_string_lossy().into_owned();
    let ca_ast = parse_source(&fs::read_to_string(&cyc_a).unwrap(), &ca_str).unwrap();
    assert!(bind_module(&ca_ast, &ca_str, &mut loader, None).diagnostics.iter().any(|d| d.code == "TY103"));
}

#[test]
fn test_pyi_stub_loading_and_typy_priority()
{
    let tmp = TempDir::new("pyi");
    let stub = tmp.write(
        "extlib.pyi",
        "from typing import Final, NotRequired, Protocol, TypedDict\n\
         VERSION: Final[int]\n\
         type UserId = int\n\
         class Config(TypedDict):\n    host: str\n    port: NotRequired[int]\n\
         class Greeter(Protocol):\n    def greet(self, name: str) -> str: ...\n\
         def add(a: int, b: int = ...) -> int: ...\n",
    );
    let (syms, env, diags) = load_pyi_symbols(&stub);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(syms["VERSION"].kind, SymbolKind::Const);
    assert_eq!(syms["VERSION"].ty, TType::int());
    assert_eq!(env["UserId"], TType::int());
    let TType::TypedDict(cfg) = &env["Config"] else { panic!("expected TypedDict"); };
    assert!((cfg.fields[0].required, cfg.fields[1].required) == (true, false));
    assert!(matches!(env["Greeter"], TType::Interface(_)));
    assert!(matches!(syms["add"].ty, TType::Func(_)));

    tmp.write("mod.pyi", "def val() -> str: ...\n");
    tmp.write("mod.typy", "def val() -> int:\n    return 7\n");
    let mut loader = ModuleLoader::new(&[tmp.0.clone()]);
    let res = bind_module(&parse_source("from mod import val\n", "<test>").unwrap(), "<test>", &mut loader, None);
    let TType::Func(fn_t) = &res.scopes.lookup(res.root_scope, "val").unwrap().ty else { panic!("expected func"); };
    assert_eq!(*fn_t.ret, TType::int());
}

#[test]
fn test_narrowing_and_block_terminates()
{
    let env = HashMap::new();
    let opt_str = make_union(vec![TType::str(), TType::none()]);
    let str_or_int = make_union(vec![TType::str(), TType::int()]);
    let lookup = |name: &str| -> Option<TType>
    {
        match name
        {
            "x" => Some(opt_str.clone()), "y" => Some(str_or_int.clone()),
            "flag" => Some(TType::bool()), _ => None,
        }
    };
    let resolve_cls = |e: &tython::syntax::ast::Expr| -> Option<TType>
    {
        match &e.kind { ExprKind::Name(n) if n == "int" => Some(TType::int()), _ => None }
    };

    assert_eq!(filter_type(&TType::bool(), &TType::Literal(LiteralVal::Bool(true)), &env, false), TType::Literal(LiteralVal::Bool(false)));

    let m = parse_source(
        "if x is not None:\n    pass\nif isinstance(y, int):\n    pass\n\
         if 'k' in d:\n    pass\nif flag == True:\n    pass\n",
        "nar.typy",
    ).unwrap();
    let StmtKind::If { test: t_none, .. } = &m.body[0].kind else { unreachable!(); };
    let (tf, ef) = extract_narrowing(t_none, &lookup, &resolve_cls, &env);
    assert_eq!((tf.var_types.get("x"), ef.var_types.get("x")), (Some(&TType::str()), Some(&TType::none())));
    let StmtKind::If { test: t_isa, .. } = &m.body[1].kind else { unreachable!(); };
    let (tf2, ef2) = extract_narrowing(t_isa, &lookup, &resolve_cls, &env);
    assert_eq!((tf2.var_types.get("y"), ef2.var_types.get("y")), (Some(&TType::int()), Some(&TType::str())));
    let StmtKind::If { test: t_in, .. } = &m.body[2].kind else { unreachable!(); };
    let (tf3, _) = extract_narrowing(t_in, &lookup, &resolve_cls, &env);
    let combined = combine_facts(&tf, &tf3);
    assert!(combined.dict_keys.get("d").is_some_and(|ks| ks.contains("lit:str:\"k\"")));
    assert!(!drop_var_facts(&combined, "d").dict_keys.contains_key("d"));
    let StmtKind::If { test: t_bool, .. } = &m.body[3].kind else { unreachable!(); };
    let (tb, eb) = extract_narrowing(t_bool, &lookup, &resolve_cls, &env);
    assert_eq!((tb.var_types.get("flag"), eb.var_types.get("flag")), (Some(&TType::Literal(LiteralVal::Bool(true))), Some(&TType::Literal(LiteralVal::Bool(false)))));

    let term = parse_source("if c:\n    return 1\nelse:\n    raise ValueError()\n", "t.typy").unwrap();
    assert!(block_terminates(&term.body, &HashSet::new()));
    let non_term = parse_source("if c:\n    return 1\n", "nt.typy").unwrap();
    assert!(!block_terminates(&non_term.body, &HashSet::new()));
    let try_t = parse_source("try:\n    return 1\nexcept Exception:\n    return 2\n", "tr.typy").unwrap();
    assert!(block_terminates(&try_t.body, &HashSet::new()));
    let m_ast = parse_source("match v:\n    case 1:\n        return 1\n", "m.typy").unwrap();
    assert!(block_terminates(&m_ast.body, &HashSet::from([m_ast.body[0].id])));
    let m_bool = parse_source("if x is not None and isinstance(y, int):\n    pass\n", "mb.typy").unwrap();
    let StmtKind::If { test: t_and, .. } = &m_bool.body[0].kind else { unreachable!(); };
    let (tand, _) = extract_narrowing(t_and, &lookup, &resolve_cls, &env);
    assert_eq!((tand.var_types.get("x"), tand.var_types.get("y")), (Some(&TType::str()), Some(&TType::int())));
}
