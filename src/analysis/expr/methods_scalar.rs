//! Built-in method signatures for scalar types (`int`, `bool`, `float`, `str`, `bytes`) and unbound lookups.

use crate::analysis::modules::stdlib::builder::file_io_class;
use crate::analysis::expr::methods_map::container_method;
use crate::types::typesys::{make_union, FuncType, ParamKind, ParamType, TType};

pub(super) fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
pub(super) fn va(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::VarArgs) }
pub(super) fn kw(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwArgs) }
pub(super) fn ko(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwOnly) }
pub(super) fn fn_t(params: Vec<ParamType>, ret: TType) -> TType { TType::Func(FuncType::simple(params, ret)) }

/// Built-in methods available on `int` and `bool` instances.
pub(crate) fn int_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "bit_length" | "bit_count" | "conjugate" | "__abs__" | "__neg__" | "__pos__" | "__invert__"
        | "__int__" => Some(fn_t(vec![], TType::int())),
        "__float__" => Some(fn_t(vec![], TType::float())),
        "__str__" | "__repr__" => Some(fn_t(vec![], TType::str())),
        "to_bytes" => Some(fn_t(vec![p("length", TType::int(), true), p("byteorder", TType::str(), true)], TType::bytes())),
        "as_integer_ratio" => Some(fn_t(vec![], TType::Tuple { elems: vec![TType::int(), TType::int()], variadic: false })),
        _ => None,
    }
}

/// Built-in methods available on `float` instances.
pub(crate) fn float_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "is_integer" => Some(fn_t(vec![], TType::bool())),
        "hex" | "__str__" | "__repr__" => Some(fn_t(vec![], TType::str())),
        "conjugate" | "__abs__" | "__neg__" | "__pos__" | "__float__" => Some(fn_t(vec![], TType::float())),
        "__int__" => Some(fn_t(vec![], TType::int())),
        "as_integer_ratio" => Some(fn_t(vec![], TType::Tuple { elems: vec![TType::int(), TType::int()], variadic: false })),
        _ => None,
    }
}

/// Built-in methods available on `complex` instances.
pub(crate) fn complex_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "real" | "imag" => Some(TType::float()),
        "conjugate" | "__pos__" | "__neg__" => Some(fn_t(vec![], TType::complex())),
        "__abs__" => Some(fn_t(vec![], TType::float())),
        "__str__" | "__repr__" => Some(fn_t(vec![], TType::str())),
        _ => None,
    }
}

/// Built-in methods available on `str` instances.
pub(crate) fn str_method(attr: &str) -> Option<TType>
{
    let opt_s = p("s", TType::str(), true);
    let req_s = p("s", TType::str(), false);
    let sep = p("sep", make_union(vec![TType::str(), TType::none()]), true);
    let mx = p("max", TType::int(), true);
    match attr
    {
        "strip" | "lstrip" | "rstrip" => Some(fn_t(vec![opt_s], TType::str())),
        "lower" | "upper" | "title" => Some(fn_t(vec![], TType::str())),
        "split" | "rsplit" => Some(fn_t(vec![sep, mx], TType::List(Box::new(TType::str())))),
        "splitlines" => Some(fn_t(vec![], TType::List(Box::new(TType::str())))),
        "join" => Some(fn_t(vec![p("items", TType::Iterable(Box::new(TType::str())), false)], TType::str())),
        "replace" => Some(fn_t(vec![req_s, p("new", TType::str(), false), mx], TType::str())),
        "startswith" | "endswith" => Some(fn_t(vec![req_s], TType::bool())),
        "find" | "rfind" | "index" | "count" => Some(fn_t(vec![req_s], TType::int())),
        "encode" => Some(fn_t(vec![p("encoding", TType::str(), true), p("errors", TType::str(), true)], TType::bytes())),
        "ljust" | "rjust" | "center" => Some(fn_t(vec![p("width", TType::int(), false), p("fillchar", TType::str(), true)], TType::str())),
        "zfill" => Some(fn_t(vec![p("width", TType::int(), false)], TType::str())),
        "format" => Some(fn_t(vec![va("args", TType::Unknown), kw("kwargs", TType::Unknown)], TType::str())),
        "isdigit" | "isalpha" | "isalnum" | "isspace" => Some(fn_t(vec![], TType::bool())),
        _ => None,
    }
}

/// Built-in methods available on `bytes` instances.
pub(crate) fn bytes_method(attr: &str) -> Option<TType>
{
    let (sep, mx, opt_b, req_b) = (p("sep", make_union(vec![TType::bytes(), TType::none()]), true), p("max", TType::int(), true), p("b", TType::bytes(), true), p("b", TType::bytes(), false));
    let i_opt = p("i", TType::int(), true);
    match attr
    {
        "decode" => Some(fn_t(vec![p("encoding", TType::str(), true), p("errors", TType::str(), true)], TType::str())),
        "upper" | "lower" | "title" | "capitalize" | "swapcase" => Some(fn_t(vec![], TType::bytes())),
        "strip" | "lstrip" | "rstrip" => Some(fn_t(vec![opt_b], TType::bytes())),
        "split" | "rsplit" => Some(fn_t(vec![sep, mx], TType::List(Box::new(TType::bytes())))),
        "splitlines" => Some(fn_t(vec![p("keepends", TType::bool(), true)], TType::List(Box::new(TType::bytes())))),
        "join" => Some(fn_t(vec![p("items", TType::Iterable(Box::new(TType::bytes())), false)], TType::bytes())),
        "replace" => Some(fn_t(vec![req_b, p("new", TType::bytes(), false), mx], TType::bytes())),
        "removeprefix" | "removesuffix" => Some(fn_t(vec![req_b], TType::bytes())),
        "startswith" | "endswith" => Some(fn_t(vec![p("prefix", make_union(vec![TType::bytes(), TType::Tuple { elems: vec![TType::bytes()], variadic: true }]), false)], TType::bool())),
        "find" | "rfind" | "index" | "rindex" | "count" => Some(fn_t(vec![req_b, i_opt.clone(), i_opt], TType::int())),
        "isdigit" | "isalpha" | "isalnum" | "isascii" | "islower" | "isupper" | "isspace" | "istitle" => Some(fn_t(vec![], TType::bool())),
        "hex" => Some(fn_t(vec![p("sep", TType::str(), true), p("bytes_per_sep", TType::int(), true)], TType::str())),
        "center" | "ljust" | "rjust" => Some(fn_t(vec![p("width", TType::int(), false), p("fillbyte", TType::bytes(), true)], TType::bytes())),
        "zfill" => Some(fn_t(vec![p("width", TType::int(), false)], TType::bytes())),
        "partition" | "rpartition" => Some(fn_t(vec![req_b], TType::Tuple { elems: vec![TType::bytes(), TType::bytes(), TType::bytes()], variadic: false })),
        "expandtabs" => Some(fn_t(vec![p("tabsize", TType::int(), true)], TType::bytes())),
        _ => None,
    }
}

/// Resolve unbound builtin methods like `str.lower` -> `Callable[[str], str]` (`#165`, `#200`).
pub(crate) fn unbound_builtin_method(type_name: &str, attr: &str) -> Option<TType>
{
    let (recv, tps) = match type_name
    {
        "int" => (TType::int(), vec![]), "float" => (TType::float(), vec![]), "complex" => (TType::complex(), vec![]), "bool" => (TType::bool(), vec![]),
        "str" => (TType::str(), vec![]), "bytes" => (TType::bytes(), vec![]),
        "list" => (TType::List(Box::new(TType::TypeVar { name: "T".into(), bound: None })), vec!["T".into()]),
        "set" => (TType::Set(Box::new(TType::TypeVar { name: "T".into(), bound: None })), vec!["T".into()]),
        "dict" => (TType::Dict(Box::new(TType::TypeVar { name: "K".into(), bound: None }), Box::new(TType::TypeVar { name: "V".into(), bound: None })), vec!["K".into(), "V".into()]),
        "tuple" => (TType::Tuple { elems: vec![TType::TypeVar { name: "T".into(), bound: None }], variadic: true }, vec!["T".into()]),
        _ => return None,
    };
    let TType::Func(mut f) = container_method(&recv, attr)? else { return None; };
    f.params.insert(0, ParamType::new("self", recv, false));
    f.type_params = tps;
    Some(TType::Func(f))
}

/// Extra fallback `FuncType` values for built-in functions referenced as first-class values.
pub(crate) fn lookup_extra_builtin(name: &str) -> Option<TType>
{
    let u = TType::Unknown;
    let it_u = TType::Iterable(Box::new(u.clone()));
    let iter_u = TType::Iterator(Box::new(u.clone()));
    let ty = match name
    {
        "len" => fn_t(vec![p("obj", u, false)], TType::int()),
        "range" => fn_t(vec![va("args", TType::int())], TType::Range),
        "enumerate" => fn_t(vec![p("it", it_u, false), p("start", TType::int(), true)], TType::Iterator(Box::new(TType::Tuple { elems: vec![TType::int(), TType::Unknown], variadic: false }))),
        "reversed" | "iter" => fn_t(vec![p("it", it_u, false)], iter_u),
        "zip" => fn_t(vec![va("iters", it_u)], TType::Iterator(Box::new(TType::Tuple { elems: vec![u], variadic: true }))),
        "map" | "filter" => fn_t(vec![p("fn", u, false), va("iters", it_u)], iter_u),
        "next" => fn_t(vec![p("it", iter_u, false), p("default", u.clone(), true)], u),
        "any" | "all" => fn_t(vec![p("it", it_u, false)], TType::bool()),
        "callable" | "issubclass" => fn_t(vec![va("args", u)], TType::bool()),
        "max" | "min" => fn_t(vec![va("args", u.clone())], u),
        "sum" => fn_t(vec![p("it", it_u, false), p("start", TType::float(), true)], TType::float()),
        "pow" => fn_t(vec![p("b", TType::float(), false), p("e", TType::float(), false), p("m", TType::int(), true)], TType::float()),
        "divmod" => fn_t(vec![p("a", TType::float(), false), p("b", TType::float(), false)], TType::Tuple { elems: vec![TType::float(), TType::float()], variadic: false }),
        "list" | "sorted" => fn_t(vec![p("it", it_u, true)], TType::List(Box::new(u))),
        "type" => fn_t(vec![p("obj", u, false)], TType::Type(Box::new(TType::Unknown))),
        "tuple" => fn_t(vec![p("it", it_u, true)], TType::Tuple { elems: vec![u], variadic: true }),
        "set" => fn_t(vec![p("it", it_u, true)], TType::Set(Box::new(u))),
        "dict" => fn_t(vec![p("it", u.clone(), true)], TType::Dict(Box::new(u.clone()), Box::new(u))),
        "open" => fn_t(vec![p("file", TType::str(), false), p("mode", TType::str(), true)], TType::Class(file_io_class())),
        _ => return None,
    };
    Some(ty)
}
