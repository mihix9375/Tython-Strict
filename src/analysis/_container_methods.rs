//! Built-in method signatures for primitive and container types.

use crate::types::typesys::{make_union, FuncType, ParamType, Primitive, TType};

fn p(name: &str, ty: TType, has_default: bool) -> ParamType
{
    ParamType { name: name.to_string(), ty, has_default }
}

fn fn_t(params: Vec<ParamType>, ret: TType) -> TType
{
    TType::Func(FuncType { params, ret: Box::new(ret), type_params: Vec::new() })
}

/// Return built-in method `FuncType` for `str`, `bytes`, `list`, `set`, `dict`, or `TypedDictShape`.
pub(crate) fn container_method(ty: &TType, attr: &str) -> Option<TType>
{
    match ty
    {
        TType::Primitive(Primitive::Str) => str_method(attr),
        TType::Primitive(Primitive::Bytes) => bytes_method(attr),
        TType::List(elem) => list_method(elem, attr),
        TType::Set(elem) => set_method(elem, attr),
        TType::Dict(k, v) => dict_method(ty, k, v, attr),
        TType::TypedDict(shape) =>
        {
            let vals: Vec<TType> = shape.fields.iter().map(|f| f.ty.clone()).collect();
            let val_u = if vals.is_empty() { TType::Unknown } else { make_union(vals) };
            match attr
            {
                "get" => Some(fn_t(
                    vec![p("k", TType::str(), false), p("d", TType::Unknown, true)],
                    make_union(vec![val_u, TType::none()]),
                )),
                "keys" => Some(fn_t(vec![], TType::List(Box::new(TType::str())))),
                "values" => Some(fn_t(vec![], TType::List(Box::new(val_u)))),
                "items" => Some(fn_t(
                    vec![],
                    TType::List(Box::new(TType::Tuple { elems: vec![TType::str(), val_u], variadic: false })),
                )),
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
        "extend" => Some(fn_t(vec![p("it", list_t, false)], TType::none())),
        "insert" => Some(fn_t(vec![p("i", TType::int(), false), p("x", e, false)], TType::none())),
        "pop" => Some(fn_t(vec![p("i", TType::int(), true)], e)),
        "clear" | "sort" | "reverse" => Some(fn_t(vec![], TType::none())),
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
        "union" | "intersection" => Some(fn_t(vec![p("other", set_t.clone(), false)], set_t)),
        _ => None,
    }
}

fn dict_method(dict_t: &TType, k: &TType, v: &TType, attr: &str) -> Option<TType>
{
    match attr
    {
        "get" => Some(fn_t(
            vec![p("k", k.clone(), false), p("d", v.clone(), true)],
            make_union(vec![v.clone(), TType::none()]),
        )),
        "keys" => Some(fn_t(vec![], TType::List(Box::new(k.clone())))),
        "values" => Some(fn_t(vec![], TType::List(Box::new(v.clone())))),
        "items" => Some(fn_t(
            vec![],
            TType::List(Box::new(TType::Tuple { elems: vec![k.clone(), v.clone()], variadic: false })),
        )),
        "pop" => Some(fn_t(vec![p("k", k.clone(), false), p("d", v.clone(), true)], v.clone())),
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
        "join" => Some(fn_t(vec![p("items", TType::List(Box::new(TType::str())), false)], TType::str())),
        "replace" => Some(fn_t(vec![req_s, p("new", TType::str(), false), mx], TType::str())),
        "startswith" | "endswith" => Some(fn_t(vec![req_s], TType::bool())),
        "find" | "rfind" | "index" | "count" => Some(fn_t(vec![req_s], TType::int())),
        "encode" => Some(fn_t(vec![], TType::bytes())),
        "isdigit" | "isalpha" | "isalnum" | "isspace" => Some(fn_t(vec![], TType::bool())),
        _ => None,
    }
}

fn bytes_method(attr: &str) -> Option<TType>
{
    let sep = p("sep", make_union(vec![TType::bytes(), TType::none()]), true);
    match attr
    {
        "decode" => Some(fn_t(vec![], TType::str())),
        "strip" => Some(fn_t(vec![], TType::bytes())),
        "split" => Some(fn_t(vec![sep], TType::List(Box::new(TType::bytes())))),
        "startswith" => Some(fn_t(vec![p("prefix", TType::bytes(), false)], TType::bool())),
        "endswith" => Some(fn_t(vec![p("suffix", TType::bytes(), false)], TType::bool())),
        _ => None,
    }
}
