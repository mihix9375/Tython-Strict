//! Built-in method signatures and fallback built-in function signatures.

use crate::analysis::_num_methods::{float_method, int_method};
use crate::analysis::_stdlib_stubs_io::file_io_class;
use crate::types::typesys::{make_union, FuncType, ParamKind, ParamType, Primitive, TType};

fn p(name: &str, ty: TType, has_default: bool) -> ParamType { ParamType::new(name, ty, has_default) }
fn va(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::VarArgs) }
fn kw(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwArgs) }
fn ko(name: &str, ty: TType) -> ParamType { ParamType::with_kind(name, ty, true, ParamKind::KwOnly) }
fn fn_t(params: Vec<ParamType>, ret: TType) -> TType
{
    TType::Func(FuncType { params, ret: Box::new(ret), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() })
}

/// Resolve unbound builtin methods like `str.lower` -> `Callable[[str], str]` (`#165`, `#200`).
pub(crate) fn unbound_builtin_method(type_name: &str, attr: &str) -> Option<TType>
{
    let (recv, tps) = match type_name
    {
        "int" => (TType::int(), vec![]), "float" => (TType::float(), vec![]), "bool" => (TType::bool(), vec![]),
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

/// Return built-in method `FuncType` for `str`, `bytes`, `list`, `set`, `dict`, `TypedDict`, `range`, or `tuple`.
pub(crate) fn container_method(ty: &TType, attr: &str) -> Option<TType>
{
    match ty
    {
        TType::Primitive(Primitive::Int | Primitive::Bool) => int_method(attr),
        TType::Primitive(Primitive::Float) => float_method(attr),
        TType::Primitive(Primitive::Str) => str_method(attr),
        TType::Primitive(Primitive::Bytes) => bytes_method(attr),
        TType::List(elem) => list_method(elem, attr),
        TType::Sequence(elem) => match attr { "index" | "count" => Some(fn_t(vec![p("x", (**elem).clone(), false)], TType::int())), _ => None },
        TType::Set(elem) => set_method(elem, attr),
        TType::Dict(k, v) => dict_method(ty, k, v, attr),
        TType::Mapping(kv) => match attr
        {
            "get" => Some(fn_t(vec![p("k", kv.0.clone(), false), p("d", kv.1.clone(), true)], make_union(vec![kv.1.clone(), TType::none()]))),
            "keys" => Some(fn_t(vec![], TType::DictView(Box::new(kv.0.clone())))),
            "values" => Some(fn_t(vec![], TType::DictView(Box::new(kv.1.clone())))),
            "items" => Some(fn_t(vec![], TType::DictView(Box::new(TType::Tuple { elems: vec![kv.0.clone(), kv.1.clone()], variadic: false })))),
            _ => None,
        },
        TType::Range => match attr { "count" | "index" => Some(fn_t(vec![p("x", TType::int(), false)], TType::int())), _ => None },
        TType::Tuple { elems, .. } =>
        {
            let u = if elems.is_empty() { TType::Unknown } else { make_union(elems.clone()) };
            match attr { "count" | "index" => Some(fn_t(vec![p("x", u, false)], TType::int())), _ => None }
        }
        TType::TypedDict(shape) =>
        {
            let vals: Vec<TType> = shape.fields.iter().map(|f| f.ty.clone()).collect();
            let val_u = if vals.is_empty() { TType::Unknown } else { make_union(vals) };
            match attr
            {
                "get" => Some(fn_t(vec![p("k", TType::str(), false), p("d", TType::Unknown, true)], make_union(vec![val_u, TType::none()]))),
                "keys" => Some(fn_t(vec![], TType::DictView(Box::new(TType::str())))),
                "values" => Some(fn_t(vec![], TType::DictView(Box::new(val_u)))),
                "items" => Some(fn_t(vec![], TType::DictView(Box::new(TType::Tuple { elems: vec![TType::str(), val_u], variadic: false })))),
                "copy" => Some(fn_t(vec![], ty.clone())),
                _ => None,
            }
        }
        _ => None,
    }
}

fn list_method(elem: &TType, attr: &str) -> Option<TType>
{
    let e = elem.clone();
    let list_t = TType::List(Box::new(e.clone()));
    match attr
    {
        "append" | "remove" => Some(fn_t(vec![p("x", e, false)], TType::none())),
        "extend" => Some(fn_t(vec![p("it", TType::Iterable(Box::new(e)), false)], TType::none())),
        "insert" => Some(fn_t(vec![p("i", TType::int(), false), p("x", e, false)], TType::none())),
        "pop" => Some(fn_t(vec![p("i", TType::int(), true)], e)),
        "clear" | "reverse" => Some(fn_t(vec![], TType::none())),
        "sort" => Some(fn_t(vec![ko("key", TType::Unknown), ko("reverse", TType::bool())], TType::none())),
        "copy" => Some(fn_t(vec![], list_t)),
        "index" | "count" => Some(fn_t(vec![p("x", e, false)], TType::int())),
        _ => None,
    }
}

fn set_method(elem: &TType, attr: &str) -> Option<TType>
{
    let e = elem.clone();
    let set_t = TType::Set(Box::new(e.clone()));
    match attr
    {
        "add" | "remove" | "discard" => Some(fn_t(vec![p("x", e, false)], TType::none())),
        "pop" => Some(fn_t(vec![], e)),
        "clear" => Some(fn_t(vec![], TType::none())),
        "copy" => Some(fn_t(vec![], set_t)),
        "union" | "intersection" | "difference" => Some(fn_t(vec![p("other", set_t.clone(), false)], set_t)),
        _ => None,
    }
}

fn dict_method(dict_t: &TType, k: &TType, v: &TType, attr: &str) -> Option<TType>
{
    match attr
    {
        "get" => Some(fn_t(vec![p("k", k.clone(), false), p("d", v.clone(), true)], make_union(vec![v.clone(), TType::none()]))),
        "keys" => Some(fn_t(vec![], TType::DictView(Box::new(k.clone())))),
        "values" => Some(fn_t(vec![], TType::DictView(Box::new(v.clone())))),
        "items" => Some(fn_t(vec![], TType::DictView(Box::new(TType::Tuple { elems: vec![k.clone(), v.clone()], variadic: false })))),
        "pop" => Some(fn_t(vec![p("k", k.clone(), false), p("d", TType::Unknown, true)], make_union(vec![v.clone(), TType::Unknown]))),
        "clear" => Some(fn_t(vec![], TType::none())),
        "copy" => Some(fn_t(vec![], dict_t.clone())),
        "update" => Some(fn_t(vec![p("other", dict_t.clone(), false)], TType::none())),
        _ => None,
    }
}

fn str_method(attr: &str) -> Option<TType>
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

fn bytes_method(attr: &str) -> Option<TType>
{
    let sep = p("sep", make_union(vec![TType::bytes(), TType::none()]), true);
    match attr
    {
        "decode" => Some(fn_t(vec![p("encoding", TType::str(), true), p("errors", TType::str(), true)], TType::str())), "strip" => Some(fn_t(vec![], TType::bytes())),
        "split" => Some(fn_t(vec![sep], TType::List(Box::new(TType::bytes())))),
        "startswith" => Some(fn_t(vec![p("prefix", TType::bytes(), false)], TType::bool())),
        "endswith" => Some(fn_t(vec![p("suffix", TType::bytes(), false)], TType::bool())),
        _ => None,
    }
}
