//! Built-in stdlib stubs for OS, I/O, pathlib, regex, JSON, sys, and subprocess.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use crate::analysis::module_loader::{ModuleExports, ModuleKind};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType};

pub(super) fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
pub(super) fn va(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::VarArgs) }
pub(super) fn kw(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwArgs) }
pub(super) fn fld(name: &str, ty: TType) -> FieldSpec { FieldSpec::new(name, ty, true, false) }
pub(super) fn fn_t(params: Vec<ParamType>, ret: TType) -> FuncType
{
    FuncType { params, ret: Box::new(ret), type_params: Vec::new(), is_async: false }
}

pub(super) fn mk_cls(name: &str, attrs: Vec<FieldSpec>, methods: Vec<(&str, FuncType)>) -> ClassType
{
    ClassType
    {
        name: name.to_string(), attrs, type_params: Vec::new(),
        methods: methods.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        bases: Vec::new(), base_types: Vec::new(), private_methods: BTreeSet::new(),
        properties: Vec::new(), static_methods: BTreeSet::new(), class_methods: BTreeSet::new(), is_frozen: false,
    }
}

pub(super) struct StubMod { name: String, symbols: HashMap<String, Symbol>, type_env: TypeEnv }

impl StubMod
{
    pub(super) fn new(name: &str) -> Self { Self { name: name.to_string(), symbols: HashMap::new(), type_env: HashMap::new() } }
    pub(super) fn c(&mut self, n: &str, t: TType) { self.symbols.insert(n.into(), Symbol::new(n, t, SymbolKind::Const, 1, 1, false)); }
    pub(super) fn cs(&mut self, ns: &[&str], t: &TType) { for n in ns { self.c(n, t.clone()); } }
    pub(super) fn f(&mut self, n: &str, ps: Vec<ParamType>, r: TType) { self.symbols.insert(n.into(), Symbol::new(n, TType::Func(fn_t(ps, r)), SymbolKind::Func, 1, 1, false)); }
    pub(super) fn gf(&mut self, n: &str, tps: &[&str], ps: Vec<ParamType>, r: TType) { self.symbols.insert(n.into(), Symbol::new(n, TType::Func(FuncType { params: ps, ret: Box::new(r), type_params: tps.iter().map(|s| s.to_string()).collect(), is_async: false }), SymbolKind::Func, 1, 1, false)); }
    pub(super) fn fs(&mut self, ns: &[&str], ps: &[ParamType], r: &TType) { for n in ns { self.f(n, ps.to_vec(), r.clone()); } }
    pub(super) fn v(&mut self, n: &str, r: TType) { self.f(n, vec![va("args", TType::Unknown), kw("kwargs", TType::Unknown)], r); }
    pub(super) fn vs(&mut self, ns: &[&str], r: &TType) { for n in ns { self.v(n, r.clone()); } }
    pub(super) fn sub(&mut self, n: &str, e: ModuleExports) { self.symbols.insert(n.into(), Symbol::new(n, TType::Module(e.to_module_type()), SymbolKind::Import, 1, 1, false)); }
    pub(super) fn cls(&mut self, c: ClassType)
    {
        let cn = c.name.clone(); let ct = TType::Class(c);
        self.type_env.insert(cn.clone(), ct.clone());
        self.symbols.insert(cn.clone(), Symbol::new(cn, TType::Type(Box::new(ct)), SymbolKind::Class, 1, 1, false));
    }
    pub(super) fn build(self) -> ModuleExports
    {
        ModuleExports
        {
            name: self.name.clone(), symbols: self.symbols, type_env: self.type_env, private_names: BTreeSet::new(),
            source_path: PathBuf::from(format!("<stdlib:{}>", self.name)), kind: ModuleKind::Pyi, diagnostics: Vec::new(),
        }
    }
}

/// Built-in `TextIOWrapper` class returned by `open()`.
pub(crate) fn file_io_class() -> ClassType
{
    let sr = TType::TypeRef("TextIOWrapper".to_string());
    let sp = p("self", sr.clone(), false);
    mk_cls("TextIOWrapper", vec![], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("read", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::str())),
        ("readline", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::str())),
        ("readlines", fn_t(vec![sp.clone(), p("hint", TType::int(), true)], TType::List(Box::new(TType::str())))),
        ("write", fn_t(vec![sp.clone(), p("s", TType::str(), false)], TType::int())),
        ("writelines", fn_t(vec![sp.clone(), p("lines", TType::Iterable(Box::new(TType::str())), false)], TType::none())),
        ("close", fn_t(vec![sp.clone()], TType::none())), ("flush", fn_t(vec![sp.clone()], TType::none())),
        ("seek", fn_t(vec![sp.clone(), p("off", TType::int(), false), p("w", TType::int(), true)], TType::int())),
        ("tell", fn_t(vec![sp.clone()], TType::int())),
        ("__enter__", fn_t(vec![sp.clone()], sr)), ("__exit__", fn_t(vec![sp, va("a", TType::Unknown)], TType::none())),
    ])
}

/// Lookup I/O, OS, and system stdlib modules.
pub(crate) fn lookup_io_stdlib(module: &str) -> Option<ModuleExports>
{
    let opt_s = TType::Union(vec![TType::str(), TType::none()]);
    let ls = TType::List(Box::new(TType::str()));
    let sp = p("self", TType::Unknown, false);
    let mut m = StubMod::new(module);
    match module
    {
        "os.path" =>
        {
            m.c("sep", TType::str()); m.f("join", vec![va("paths", TType::str())], TType::str());
            let ps = &[p("path", TType::str(), false)];
            m.fs(&["exists", "isfile", "isdir", "isabs", "islink"], ps, &TType::bool());
            m.fs(&["abspath", "realpath", "basename", "dirname", "normpath", "expanduser"], ps, &TType::str());
            m.fs(&["split", "splitext"], ps, &TType::Tuple { elems: vec![TType::str(), TType::str()], variadic: false });
            m.f("getsize", ps.to_vec(), TType::int());
        }
        "os" =>
        {
            if let Some(sub) = lookup_io_stdlib("os.path") { m.sub("path", sub); }
            m.cs(&["name", "sep", "linesep"], &TType::str());
            m.c("environ", TType::Dict(Box::new(TType::str()), Box::new(TType::str())));
            m.f("getcwd", vec![], TType::str()); m.f("chdir", vec![p("path", TType::str(), false)], TType::none());
            m.f("listdir", vec![p("path", TType::str(), true)], ls.clone());
            m.f("makedirs", vec![p("name", TType::str(), false), p("exist_ok", TType::bool(), true)], TType::none());
            m.fs(&["mkdir", "remove", "unlink", "rmdir"], &[p("path", TType::str(), false)], &TType::none());
            m.f("rename", vec![p("src", TType::str(), false), p("dst", TType::str(), false)], TType::none());
            m.f("getenv", vec![p("key", TType::str(), false), p("default", opt_s.clone(), true)], opt_s);
            m.f("getpid", vec![], TType::int()); m.f("cpu_count", vec![], TType::Union(vec![TType::int(), TType::none()]));
            m.f("urandom", vec![p("size", TType::int(), false)], TType::bytes());
            m.v("walk", TType::Iterator(Box::new(TType::Tuple { elems: vec![TType::str(), ls.clone(), ls], variadic: false })));
        }
        "sys" =>
        {
            m.cs(&["argv", "path"], &ls); m.cs(&["version", "platform", "executable"], &TType::str());
            m.c("maxsize", TType::int()); m.cs(&["stdin", "stdout", "stderr"], &TType::Class(file_io_class()));
            m.f("exit", vec![p("code", TType::Unknown, true)], TType::Never);
            m.f("getsizeof", vec![p("obj", TType::Unknown, false)], TType::int());
        }
        "io" =>
        {
            let fio = file_io_class(); m.cls(fio.clone());
            for n in ["StringIO", "BufferedReader", "BufferedWriter", "IOBase"] { let mut c = fio.clone(); c.name = n.into(); m.cls(c); }
            m.cls(mk_cls("BytesIO", vec![], vec![
                ("__init__", fn_t(vec![sp.clone(), p("init", TType::bytes(), true)], TType::none())),
                ("read", fn_t(vec![sp.clone(), p("n", TType::int(), true)], TType::bytes())),
                ("write", fn_t(vec![sp.clone(), p("b", TType::bytes(), false)], TType::int())),
                ("getvalue", fn_t(vec![sp.clone()], TType::bytes())), ("close", fn_t(vec![sp], TType::none())),
            ]));
        }
        "pathlib" => { build_pathlib(&mut m); }
        "json" =>
        {
            m.f("loads", vec![p("s", TType::Union(vec![TType::str(), TType::bytes()]), false)], TType::Unknown);
            m.f("dumps", vec![p("obj", TType::Unknown, false), kw("kw", TType::Unknown)], TType::str());
            m.f("load", vec![p("fp", TType::Unknown, false)], TType::Unknown);
            m.f("dump", vec![p("obj", TType::Unknown, false), p("fp", TType::Unknown, false), kw("kw", TType::Unknown)], TType::none());
            m.cls(mk_cls("JSONDecodeError", vec![fld("msg", TType::str())], vec![]));
        }
        "csv" => { m.vs(&["reader", "writer", "DictReader", "DictWriter"], &TType::Unknown); }
        "re" => { build_re(&mut m); }
        "subprocess" =>
        {
            m.cs(&["PIPE", "STDOUT", "DEVNULL"], &TType::int());
            let cp = mk_cls("CompletedProcess", vec![fld("returncode", TType::int()), fld("stdout", TType::Unknown), fld("stderr", TType::Unknown)], vec![]);
            m.cls(cp.clone()); m.f("run", vec![p("args", TType::Unknown, false), kw("kw", TType::Unknown)], TType::Class(cp));
            m.v("check_output", TType::Unknown); m.vs(&["check_call", "call"], &TType::int());
            for c in ["Popen", "CalledProcessError", "TimeoutExpired"] { m.cls(mk_cls(c, vec![], vec![("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none()))])); }
        }
        _ => return None,
    }
    Some(m.build())
}

fn build_pathlib(m: &mut StubMod)
{
    let pr = TType::TypeRef("Path".into()); let sp = p("self", pr.clone(), false);
    let cls = mk_cls("Path", vec![
        fld("name", TType::str()), fld("stem", TType::str()), fld("suffix", TType::str()),
        fld("parent", pr.clone()), fld("parts", TType::Tuple { elems: vec![TType::str()], variadic: true }),
    ], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::str())], TType::none())),
        ("exists", fn_t(vec![sp.clone()], TType::bool())), ("is_file", fn_t(vec![sp.clone()], TType::bool())),
        ("is_dir", fn_t(vec![sp.clone()], TType::bool())), ("read_text", fn_t(vec![sp.clone()], TType::str())),
        ("write_text", fn_t(vec![sp.clone(), p("d", TType::str(), false)], TType::int())),
        ("read_bytes", fn_t(vec![sp.clone()], TType::bytes())), ("write_bytes", fn_t(vec![sp.clone(), p("d", TType::bytes(), false)], TType::int())),
        ("mkdir", fn_t(vec![sp.clone(), p("parents", TType::bool(), true), p("exist_ok", TType::bool(), true)], TType::none())),
        ("unlink", fn_t(vec![sp.clone()], TType::none())), ("resolve", fn_t(vec![sp.clone()], pr.clone())),
        ("joinpath", fn_t(vec![sp.clone(), va("other", TType::str())], pr.clone())),
        ("iterdir", fn_t(vec![sp.clone()], TType::Iterator(Box::new(pr.clone())))),
        ("glob", fn_t(vec![sp, p("pat", TType::str(), false)], TType::Iterator(Box::new(pr.clone())))),
        ("cwd", fn_t(vec![], pr.clone())), ("home", fn_t(vec![], pr)),
    ]);
    let mut pure = cls.clone(); pure.name = "PurePath".into(); m.cls(cls); m.cls(pure);
}

fn build_re(m: &mut StubMod)
{
    m.cs(&["IGNORECASE", "MULTILINE", "DOTALL"], &TType::int());
    let sp = p("self", TType::Unknown, false);
    let mc = mk_cls("Match", vec![], vec![
        ("group", fn_t(vec![sp.clone(), p("g", TType::int(), true)], TType::str())),
        ("groups", fn_t(vec![sp.clone()], TType::Tuple { elems: vec![TType::str()], variadic: true })),
        ("start", fn_t(vec![sp.clone()], TType::int())), ("end", fn_t(vec![sp.clone()], TType::int())),
    ]);
    let om = TType::Union(vec![TType::Class(mc.clone()), TType::none()]);
    let pc = mk_cls("Pattern", vec![fld("pattern", TType::str())], vec![
        ("match", fn_t(vec![sp.clone(), p("s", TType::str(), false)], om.clone())),
        ("search", fn_t(vec![sp.clone(), p("s", TType::str(), false)], om.clone())),
        ("findall", fn_t(vec![sp.clone(), p("s", TType::str(), false)], TType::List(Box::new(TType::str())))),
        ("sub", fn_t(vec![sp, p("r", TType::str(), false), p("s", TType::str(), false)], TType::str())),
    ]);
    m.cls(mc); m.cls(pc.clone()); m.f("compile", vec![p("p", TType::str(), false), p("f", TType::int(), true)], TType::Class(pc));
    let ps = &[p("p", TType::str(), false), p("s", TType::str(), false), p("f", TType::int(), true)];
    m.fs(&["match", "search", "fullmatch"], ps, &om); m.fs(&["findall", "split"], ps, &TType::List(Box::new(TType::str())));
    m.f("finditer", ps.to_vec(), TType::Iterator(Box::new(TType::Unknown)));
    m.f("sub", vec![p("p", TType::str(), false), p("r", TType::str(), false), p("s", TType::str(), false), p("c", TType::int(), true), p("f", TType::int(), true)], TType::str());
    m.f("subn", vec![p("p", TType::str(), false), p("r", TType::str(), false), p("s", TType::str(), false)], TType::Tuple { elems: vec![TType::str(), TType::int()], variadic: false });
    m.f("escape", vec![p("p", TType::str(), false)], TType::str());
}
