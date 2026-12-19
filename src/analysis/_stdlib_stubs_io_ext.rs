//! Extra I/O, `SupportsWrite`, and `_CacheInfo` stdlib stub helpers (`#137`, `#138`, `#172`).

use crate::analysis::_stdlib_stubs_io::{fld, fn_t, mk_cls, p, va};
use crate::types::typesys::{ClassType, InterfaceType, TType};

/// Built-in `BufferedIOBase` class returned by binary `open(..., "*b")` (`#137`).
pub(crate) fn binary_file_io_class() -> ClassType
{
    let sr = TType::TypeRef("BufferedIOBase".to_string());
    let sp = p("self", sr.clone(), false);
    mk_cls("BufferedIOBase", vec![fld("closed", TType::bool())], vec![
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

/// Structural `SupportsWrite[str]` protocol required by `print(file=...)` (`#138`).
pub(crate) fn supports_write_iface() -> TType
{
    TType::Interface(InterfaceType
    {
        name: "SupportsWrite".to_string(),
        attrs: Vec::new(),
        methods: vec![("write".to_string(), fn_t(vec![p("self", TType::Unknown, false), p("s", TType::str(), false)], TType::Unknown))],
        type_params: Vec::new(),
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
