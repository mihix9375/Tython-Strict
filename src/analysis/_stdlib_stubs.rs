//! Built-in stdlib stubs for math, typing, collections, itertools, time, datetime, etc.

use crate::analysis::_stdlib_stubs_extra::lookup_extra_stdlib;
use crate::analysis::_stdlib_stubs_io::{fld, fn_t, kw, lookup_io_stdlib, mk_cls, p, va, StubMod};
use crate::analysis::module_loader::ModuleExports;
use crate::analysis::scope::TYPING_SYMBOLS;
use crate::types::typesys::{FuncType, ParamKind, ParamType, TType};

/// Lookup any built-in stdlib module stub by dotted name.
pub(crate) fn lookup_stdlib_module(module: &str) -> Option<ModuleExports>
{
    if let Some(exp) = lookup_io_stdlib(module).or_else(|| lookup_extra_stdlib(module)) { return Some(exp); }
    let flt1 = &[p("x", TType::float(), false)];
    let flt2 = &[p("x", TType::float(), false), p("y", TType::float(), false)];
    let int1 = &[p("n", TType::int(), false)];
    let int2 = &[p("a", TType::int(), false), p("b", TType::int(), false)];
    let sp = p("self", TType::Unknown, false);
    let mut m = StubMod::new(module);
    match module
    {
        "math" =>
        {
            m.cs(&["pi", "e", "tau", "inf", "nan"], &TType::float());
            m.fs(&["sqrt", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh",
                "fabs", "log", "log10", "log2", "exp", "degrees", "radians", "gamma", "lgamma"], flt1, &TType::float());
            m.fs(&["atan2", "pow", "hypot", "copysign", "fmod", "remainder"], flt2, &TType::float());
            m.fs(&["floor", "ceil", "trunc"], flt1, &TType::int());
            m.fs(&["isnan", "isinf", "isfinite"], flt1, &TType::bool());
            m.fs(&["factorial", "isqrt"], int1, &TType::int());
            m.fs(&["gcd", "lcm", "comb", "perm"], int2, &TType::int());
            m.f("prod", vec![p("it", TType::Iterable(Box::new(TType::float())), false)], TType::float());
        }
        "typing" =>
        {
            for s in TYPING_SYMBOLS { m.c(s, TType::Unknown); }
            m.cs(&["Iterable", "Iterator", "Awaitable", "Sequence", "Mapping", "MutableMapping", "AsyncIterator", "Protocol", "Final"], &TType::Unknown);
            m.f("cast", vec![p("typ", TType::Unknown, false), p("val", TType::Unknown, false)], TType::Unknown);
            let tv_f = TType::TypeVar { name: "F".into(), bound: None };
            m.gf("overload", &["F"], vec![p("fn", tv_f.clone(), false)], tv_f.clone());
            m.gf("final", &["F"], vec![p("fn", tv_f.clone(), false)], tv_f);
            m.c("TYPE_CHECKING", TType::bool());
        }
        "collections" =>
        {
            if let Some(sub) = lookup_extra_stdlib("collections.abc") { m.sub("abc", sub); }
            for c in ["defaultdict", "Counter", "deque", "OrderedDict"]
            {
                m.cls(mk_cls(c, vec![], vec![("__init__", fn_t(vec![sp.clone(), va("a", TType::Unknown), kw("kw", TType::Unknown)], TType::none()))]));
            }
            m.v("namedtuple", TType::Unknown);
        }
        "itertools" =>
        {
            m.vs(&["chain", "islice", "repeat", "count", "cycle", "product", "permutations",
                "combinations", "groupby", "accumulate", "zip_longest", "takewhile", "dropwhile",
                "filterfalse", "starmap", "tee"], &TType::Iterator(Box::new(TType::Unknown)));
        }
        "functools" =>
        {
            let tv_f = TType::TypeVar { name: "F".into(), bound: None };
            let id_dec = TType::Func(FuncType { params: vec![p("f", tv_f.clone(), false)], ret: Box::new(tv_f.clone()), type_params: vec!["F".into()], is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() });
            m.vs(&["reduce", "partial", "cmp_to_key"], &TType::Unknown);
            m.gf("cache", &["F"], vec![p("f", tv_f.clone(), false)], tv_f.clone());
            m.gf("total_ordering", &["F"], vec![p("cls", tv_f.clone(), false)], tv_f);
            m.f("lru_cache", vec![p("maxsize", TType::Union(vec![TType::int(), TType::none()]), true), p("typed", TType::bool(), true)], id_dec.clone());
            m.f("wraps", vec![p("wrapped", TType::Unknown, false), va("a", TType::Unknown), kw("kw", TType::Unknown)], id_dec);
        }
        "dataclasses" =>
        {
            let ko = |n: &str, t: TType| ParamType::with_kind(n, t, true, ParamKind::KwOnly);
            m.vs(&["dataclass", "replace", "InitVar", "KW_ONLY"], &TType::Unknown);
            m.ty("KW_ONLY", TType::TypeRef("__dc_KW_ONLY__".into()));
            m.ty("InitVar", TType::TypeRef("__dc_InitVar__".into()));
            m.f("field", vec![ko("default", TType::Unknown), ko("default_factory", TType::Unknown), ko("init", TType::bool()), ko("repr", TType::bool()), ko("hash", TType::Unknown), ko("compare", TType::bool()), ko("metadata", TType::Unknown), ko("kw_only", TType::bool())], TType::Unknown);
            m.f("asdict", vec![p("obj", TType::Unknown, false)], TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown)));
            m.f("astuple", vec![p("obj", TType::Unknown, false)], TType::Tuple { elems: vec![TType::Unknown], variadic: true });
            m.f("is_dataclass", vec![p("obj", TType::Unknown, false)], TType::bool());
            m.f("fields", vec![p("cls", TType::Unknown, false)], TType::Tuple { elems: vec![TType::Unknown], variadic: true });
        }
        "enum" =>
        {
            let tv_f = TType::TypeVar { name: "F".into(), bound: None };
            for c in ["Enum", "IntEnum", "StrEnum", "Flag", "IntFlag"] { m.cls(mk_cls(c, vec![fld("value", TType::Unknown), fld("name", TType::str())], vec![])); }
            m.v("auto", TType::Unknown); m.gf("unique", &["F"], vec![p("cls", tv_f.clone(), false)], tv_f);
        }
        "abc" =>
        {
            let tv_f = TType::TypeVar { name: "F".into(), bound: None };
            m.cls(mk_cls("ABC", vec![], vec![])); m.cls(mk_cls("ABCMeta", vec![], vec![]));
            m.gf("abstractmethod", &["F"], vec![p("fn", tv_f.clone(), false)], tv_f);
        }
        "copy" => { m.vs(&["copy", "deepcopy"], &TType::Unknown); }
        "string" =>
        {
            m.cs(&["ascii_letters", "ascii_lowercase", "ascii_uppercase", "digits", "hexdigits", "octdigits", "punctuation", "whitespace"], &TType::str());
            m.cls(mk_cls("Template", vec![fld("template", TType::str())], vec![("__init__", fn_t(vec![sp.clone(), p("t", TType::str(), false)], TType::none())), ("substitute", fn_t(vec![sp.clone(), kw("kw", TType::Unknown)], TType::str()))]));
            m.f("capwords", vec![p("s", TType::str(), false), p("sep", TType::Union(vec![TType::str(), TType::none()]), true)], TType::str());
        }
        "time" =>
        {
            m.fs(&["time", "monotonic", "perf_counter"], &[], &TType::float());
            m.f("sleep", vec![p("secs", TType::float(), false)], TType::none());
            m.f("strftime", vec![p("fmt", TType::str(), false), p("t", TType::Unknown, true)], TType::str());
            m.f("ctime", vec![p("secs", TType::float(), true)], TType::str());
            m.vs(&["strptime", "gmtime", "localtime"], &TType::Unknown);
        }
        "datetime" => return lookup_extra_stdlib("datetime"),
        "random" =>
        {
            m.f("random", vec![], TType::float()); m.f("randint", int2.to_vec(), TType::int());
            m.f("randrange", vec![p("start", TType::int(), false), p("stop", TType::int(), true), p("step", TType::int(), true)], TType::int());
            m.f("uniform", flt2.to_vec(), TType::float()); m.f("seed", vec![p("a", TType::Unknown, true)], TType::none());
            m.f("shuffle", vec![p("x", TType::List(Box::new(TType::Unknown)), false)], TType::none()); m.vs(&["choice", "choices", "sample"], &TType::Unknown);
        }
        "hashlib" =>
        {
            let h = mk_cls("Hash", vec![], vec![
                ("update", fn_t(vec![sp.clone(), p("d", TType::bytes(), false)], TType::none())),
                ("digest", fn_t(vec![sp.clone()], TType::bytes())), ("hexdigest", fn_t(vec![sp.clone()], TType::str())),
                ("copy", fn_t(vec![sp], TType::TypeRef("Hash".into()))),
            ]);
            let ht = TType::Class(h.clone()); m.cls(h);
            m.fs(&["md5", "sha1", "sha256", "sha512", "blake2b", "blake2s"], &[p("d", TType::bytes(), true)], &ht);
            m.f("new", vec![p("name", TType::str(), false), p("d", TType::bytes(), true)], ht);
        }
        "base64" => { m.fs(&["b64encode", "b64decode", "urlsafe_b64encode", "urlsafe_b64decode", "b16encode", "b16decode", "b32encode", "b32decode"], &[p("s", TType::Union(vec![TType::bytes(), TType::str()]), false)], &TType::bytes()); }
        "struct" =>
        {
            m.f("pack", vec![p("fmt", TType::str(), false), va("v", TType::Unknown)], TType::bytes());
            m.f("unpack", vec![p("fmt", TType::str(), false), p("buf", TType::bytes(), false)], TType::Tuple { elems: vec![TType::Unknown], variadic: true });
            m.f("calcsize", vec![p("fmt", TType::str(), false)], TType::int()); m.vs(&["pack_into", "unpack_from"], &TType::Unknown);
            m.cls(mk_cls("Struct", vec![fld("size", TType::int())], vec![("__init__", fn_t(vec![sp, p("fmt", TType::str(), false)], TType::none()))]));
        }
        "tempfile" =>
        {
            m.f("mkdtemp", vec![kw("kw", TType::Unknown)], TType::str()); m.f("gettempdir", vec![], TType::str());
            m.f("mkstemp", vec![kw("kw", TType::Unknown)], TType::Tuple { elems: vec![TType::int(), TType::str()], variadic: false });
            m.vs(&["NamedTemporaryFile", "TemporaryDirectory", "TemporaryFile"], &TType::Unknown);
        }
        "shutil" =>
        {
            m.fs(&["copy", "copy2", "copyfile", "copytree", "move"], &[p("src", TType::str(), false), p("dst", TType::str(), false)], &TType::str());
            m.f("rmtree", vec![p("path", TType::str(), false)], TType::none());
            m.f("which", vec![p("cmd", TType::str(), false)], TType::Union(vec![TType::str(), TType::none()]));
            m.v("disk_usage", TType::Tuple { elems: vec![TType::int(), TType::int(), TType::int()], variadic: false }); m.v("make_archive", TType::str());
        }
        "logging" =>
        {
            m.cs(&["DEBUG", "INFO", "WARNING", "ERROR", "CRITICAL"], &TType::int());
            let lc = mk_cls("Logger", vec![fld("name", TType::str())], vec![
                ("debug", fn_t(vec![sp.clone(), p("msg", TType::Unknown, false), va("a", TType::Unknown)], TType::none())),
                ("info", fn_t(vec![sp.clone(), p("msg", TType::Unknown, false), va("a", TType::Unknown)], TType::none())),
                ("warning", fn_t(vec![sp.clone(), p("msg", TType::Unknown, false), va("a", TType::Unknown)], TType::none())),
                ("error", fn_t(vec![sp.clone(), p("msg", TType::Unknown, false), va("a", TType::Unknown)], TType::none())),
                ("critical", fn_t(vec![sp, p("msg", TType::Unknown, false), va("a", TType::Unknown)], TType::none())),
            ]);
            let lt = TType::Class(lc.clone()); m.cls(lc);
            m.f("getLogger", vec![p("name", TType::Union(vec![TType::str(), TType::none()]), true)], lt);
            m.v("basicConfig", TType::none()); m.vs(&["debug", "info", "warning", "error", "critical", "exception"], &TType::none());
        }
        "argparse" =>
        {
            let ns = mk_cls("Namespace", vec![], vec![]); let nst = TType::Class(ns.clone()); m.cls(ns);
            m.cls(mk_cls("ArgumentParser", vec![], vec![
                ("__init__", fn_t(vec![sp.clone(), kw("kw", TType::Unknown)], TType::none())),
                ("add_argument", fn_t(vec![sp.clone(), va("a", TType::str()), kw("kw", TType::Unknown)], TType::none())),
                ("parse_args", fn_t(vec![sp, p("args", TType::Union(vec![TType::List(Box::new(TType::str())), TType::none()]), true)], nst)),
            ]));
            m.v("FileType", TType::Unknown);
        }
        "urllib" => { if let Some(sub) = lookup_stdlib_module("urllib.parse") { m.sub("parse", sub); } }
        "urllib.parse" =>
        {
            let pr = mk_cls("ParseResult", vec![fld("scheme", TType::str()), fld("netloc", TType::str()), fld("path", TType::str()), fld("query", TType::str()), fld("fragment", TType::str())], vec![]);
            m.cls(pr.clone()); m.f("urlparse", vec![p("url", TType::str(), false)], TType::Class(pr));
            m.f("urlunparse", vec![p("comps", TType::Unknown, false)], TType::str()); m.f("urlencode", vec![p("query", TType::Unknown, false)], TType::str());
            m.fs(&["quote", "unquote", "quote_plus", "unquote_plus"], &[p("s", TType::str(), false)], &TType::str());
            m.f("urljoin", vec![p("base", TType::str(), false), p("url", TType::str(), false)], TType::str());
            m.f("parse_qs", vec![p("qs", TType::str(), false)], TType::Dict(Box::new(TType::str()), Box::new(TType::List(Box::new(TType::str())))));
        }
        "asyncio" =>
        {
            let tv = TType::TypeVar { name: "T".into(), bound: None };
            let aw_t = TType::Awaitable(Box::new(tv.clone()));
            m.gf("run", &["T"], vec![p("main", aw_t.clone(), false)], tv);
            m.gf("create_task", &["T"], vec![p("coro", aw_t.clone(), false)], aw_t);
            m.f("sleep", vec![p("delay", TType::float(), false)], TType::Awaitable(Box::new(TType::none())));
            m.f("gather", vec![va("aws", TType::Unknown)], TType::Awaitable(Box::new(TType::List(Box::new(TType::Unknown)))));
        }
        _ => return None,
    }
    Some(m.build())
}
