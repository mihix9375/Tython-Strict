//! Shared builder helpers and I/O protocol classes for stdlib stubs (`#137`, `#138`, `#172`).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use crate::analysis::modules::loader::{ModuleExports, ModuleKind};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, ParamKind, ParamType, TType};

pub(super) fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
pub(super) fn va(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::VarArgs) }
pub(super) fn kw(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwArgs) }
pub(super) fn fld(name: &str, ty: TType) -> FieldSpec { FieldSpec::new(name, ty, true, false) }
pub(super) fn fn_t(params: Vec<ParamType>, ret: TType) -> FuncType { FuncType::simple(params, ret) }

pub(super) fn mk_cls(name: &str, attrs: Vec<FieldSpec>, methods: Vec<(&str, FuncType)>) -> ClassType
{
    ClassType
    {
        def_id: format!("stdlib::{name}"), name: name.to_string(), attrs, type_params: Vec::new(), type_args: Vec::new(),
        methods: methods.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        bases: Vec::new(), base_types: Vec::new(), private_methods: BTreeSet::new(),
        properties: Vec::new(), static_methods: BTreeSet::new(), class_methods: BTreeSet::new(), is_frozen: false,
        is_dataclass: false, is_ordered: false, match_args: None, unsafe_hash: false, dc_eq: true,
        abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(), tp_defaults: Vec::new(), tp_bounds: Vec::new(), enum_members: None, is_enum_flag: false, is_newtype: false,
    }
}

pub(super) fn mk_exc(name: &str, parent: &str, attrs: Vec<FieldSpec>) -> ClassType
{
    let sp = p("self", TType::Unknown, false);
    let mut all_attrs = vec![fld("args", TType::Tuple { elems: vec![TType::Unknown], variadic: true })];
    all_attrs.extend(attrs);
    let mut c = mk_cls(name, all_attrs, vec![("__init__", fn_t(vec![sp, va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none()))]);
    c.bases.push(parent.to_string());
    c.base_types.push(crate::analysis::builtins::exception_class_type(parent));
    c
}

pub(super) struct StubMod { name: String, symbols: HashMap<String, Symbol>, type_env: TypeEnv }

impl StubMod
{
    pub(super) fn new(name: &str) -> Self { Self { name: name.to_string(), symbols: HashMap::new(), type_env: HashMap::new() } }
    pub(super) fn c(&mut self, n: &str, t: TType) { self.symbols.insert(n.into(), Symbol::new(n, t, SymbolKind::Const, 1, 1, false)); }
    pub(super) fn cs(&mut self, ns: &[&str], t: &TType) { for n in ns { self.c(n, t.clone()); } }
    pub(super) fn f(&mut self, n: &str, ps: Vec<ParamType>, r: TType) { self.symbols.insert(n.into(), Symbol::new(n, TType::Func(fn_t(ps, r)), SymbolKind::Func, 1, 1, false)); }
    pub(super) fn symbols_insert_func(&mut self, n: &str, f: FuncType) { self.symbols.insert(n.into(), Symbol::new(n, TType::Func(f), SymbolKind::Func, 1, 1, false)); }
    pub(super) fn gf(&mut self, n: &str, tps: &[&str], ps: Vec<ParamType>, r: TType) { self.symbols.insert(n.into(), Symbol::new(n, TType::Func(FuncType { params: ps, ret: Box::new(r), type_params: tps.iter().map(|s| s.to_string()).collect(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() }), SymbolKind::Func, 1, 1, false)); }
    pub(super) fn fs(&mut self, ns: &[&str], ps: &[ParamType], r: &TType) { for n in ns { self.f(n, ps.to_vec(), r.clone()); } }
    pub(super) fn v(&mut self, n: &str, r: TType) { self.f(n, vec![va("args", TType::Unknown), kw("kwargs", TType::Unknown)], r); }
    pub(super) fn vs(&mut self, ns: &[&str], r: &TType) { for n in ns { self.v(n, r.clone()); } }
    pub(super) fn sub(&mut self, n: &str, e: ModuleExports) { self.symbols.insert(n.into(), Symbol::new(n, TType::Module(e.to_module_type()), SymbolKind::Import, 1, 1, false)); }
    pub(super) fn ty(&mut self, n: &str, t: TType) { self.type_env.insert(n.into(), t); }
    pub(super) fn cls(&mut self, c: ClassType)
    {
        let (cid, cn) = (c.def_id.clone(), c.name.clone());
        let ct = TType::Class(c);
        self.type_env.insert(cid, ct.clone());
        self.type_env.insert(cn.clone(), ct.clone());
        self.symbols.insert(cn.clone(), Symbol::new(cn, TType::Type(Box::new(ct)), SymbolKind::Class, 1, 1, false));
    }
    pub(super) fn build(mut self) -> ModuleExports
    {
        let mod_uid = format!("stdlib:{}", self.name);
        let mut sym_tys: Vec<&mut TType> = self.symbols.values_mut().map(|s| &mut s.ty).collect();
        crate::types::unfold::qualify_exports(&mut sym_tys, &mut self.type_env, &mod_uid);
        ModuleExports { name: self.name.clone(), symbols: self.symbols, type_env: self.type_env, private_names: BTreeSet::new(), source_path: PathBuf::from(format!("<stdlib:{}>", self.name)), kind: ModuleKind::Pyi, diagnostics: Vec::new() }
    }
}

/// Build a text-I/O class whose `__enter__` returns its own `TypeRef(name)`.
pub(super) fn text_io_named(name: &str) -> ClassType
{
    let sr = TType::TypeRef(name.to_string());
    let sp = p("self", sr.clone(), false);
    mk_cls(name, vec![fld("closed", TType::bool())], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("read", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::str())),
        ("readline", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::str())),
        ("readlines", fn_t(vec![sp.clone(), p("hint", TType::int(), true)], TType::List(Box::new(TType::str())))),
        ("write", fn_t(vec![sp.clone(), p("s", TType::str(), false)], TType::int())),
        ("writelines", fn_t(vec![sp.clone(), p("lines", TType::Iterable(Box::new(TType::str())), false)], TType::none())),
        ("close", fn_t(vec![sp.clone()], TType::none())), ("flush", fn_t(vec![sp.clone()], TType::none())),
        ("seek", fn_t(vec![sp.clone(), p("off", TType::int(), false), p("w", TType::int(), true)], TType::int())),
        ("tell", fn_t(vec![sp.clone()], TType::int())),
        ("__enter__", fn_t(vec![sp.clone()], sr)), ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("__iter__", fn_t(vec![sp.clone()], TType::Iterator(Box::new(TType::str())))),
        ("__next__", fn_t(vec![sp], TType::str())),
    ])
}

/// Build a binary-I/O class whose `__enter__` returns its own `TypeRef(name)`.
pub(super) fn binary_io_named(name: &str) -> ClassType
{
    let sr = TType::TypeRef(name.to_string());
    let sp = p("self", sr.clone(), false);
    mk_cls(name, vec![fld("closed", TType::bool())], vec![
        ("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("read", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::bytes())),
        ("readline", fn_t(vec![sp.clone(), p("size", TType::int(), true)], TType::bytes())),
        ("readlines", fn_t(vec![sp.clone(), p("hint", TType::int(), true)], TType::List(Box::new(TType::bytes())))),
        ("write", fn_t(vec![sp.clone(), p("b", TType::bytes(), false)], TType::int())),
        ("writelines", fn_t(vec![sp.clone(), p("lines", TType::Iterable(Box::new(TType::bytes())), false)], TType::none())),
        ("readable", fn_t(vec![sp.clone()], TType::bool())), ("writable", fn_t(vec![sp.clone()], TType::bool())),
        ("seekable", fn_t(vec![sp.clone()], TType::bool())),
        ("close", fn_t(vec![sp.clone()], TType::none())), ("flush", fn_t(vec![sp.clone()], TType::none())),
        ("seek", fn_t(vec![sp.clone(), p("off", TType::int(), false), p("w", TType::int(), true)], TType::int())),
        ("tell", fn_t(vec![sp.clone()], TType::int())),
        ("__enter__", fn_t(vec![sp.clone()], sr)), ("__exit__", fn_t(vec![sp.clone(), va("a", TType::Unknown)], TType::none())),
        ("__iter__", fn_t(vec![sp.clone()], TType::Iterator(Box::new(TType::bytes())))),
        ("__next__", fn_t(vec![sp], TType::bytes())),
    ])
}

/// Built-in `TextIOWrapper` class returned by text `open()`.
pub(crate) fn file_io_class() -> ClassType { text_io_named("TextIOWrapper") }

/// Built-in `BufferedIOBase` class returned by binary `open(..., "*b")` (`#137`).
pub(crate) fn binary_file_io_class() -> ClassType { binary_io_named("BufferedIOBase") }

/// Structural `SupportsWrite[str]` protocol required by `print(file=...)` (`#138`).
pub(crate) fn supports_write_iface() -> TType
{
    TType::Interface(InterfaceType
    {
        name: "SupportsWrite".to_string(), attrs: Vec::new(),
        methods: vec![("write".to_string(), fn_t(vec![p("self", TType::Unknown, false), p("s", TType::str(), false)], TType::Unknown))],
        type_params: Vec::new(), tp_defaults: Vec::new(), tp_bounds: Vec::new(),
    })
}

/// NamedTuple-like `_CacheInfo` returned by `@functools.cache`/`lru_cache` `.cache_info()` (`#172`).
pub(crate) fn cache_info_class() -> TType
{
    TType::Class(mk_cls("_CacheInfo", vec![
        fld("hits", TType::int()), fld("misses", TType::int()),
        fld("maxsize", TType::Union(vec![TType::int(), TType::none()])), fld("currsize", TType::int()),
    ], vec![]))
}
