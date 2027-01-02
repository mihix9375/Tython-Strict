//! Built-in method dispatch for mappings (`dict`, `Mapping`, `TypedDict`) and all container types.

use crate::analysis::expr::methods_scalar::{bytes_method, complex_method, float_method, fn_t, int_method, p, str_method};
use crate::analysis::expr::methods_seq::{list_method, range_method, sequence_method, set_method, tuple_method};
use crate::types::typesys::{make_union, Primitive, TType, TypedDictShape};

/// Return built-in method `FuncType` for scalar, sequence, set, dict, `Mapping`, `TypedDict`, `range`, or `tuple`.
pub(crate) fn container_method(ty: &TType, attr: &str) -> Option<TType>
{
    match ty
    {
        TType::Primitive(Primitive::Int | Primitive::Bool) => int_method(attr),
        TType::Primitive(Primitive::Float) => float_method(attr),
        TType::Primitive(Primitive::Complex) => complex_method(attr),
        TType::Primitive(Primitive::Str) => str_method(attr),
        TType::Primitive(Primitive::Bytes) => bytes_method(attr),
        TType::List(elem) => list_method(elem, attr),
        TType::Sequence(elem) => sequence_method(elem, attr),
        TType::Set(elem) => set_method(elem, attr),
        TType::Dict(k, v) => dict_method(ty, k, v, attr),
        TType::Mapping(kv) => mapping_method(&kv.0, &kv.1, attr),
        TType::Range => range_method(attr),
        TType::Tuple { elems, .. } => tuple_method(elems, attr),
        TType::TypedDict(shape) => typed_dict_method(ty, shape, attr),
        TType::Generator(g) => match attr
        {
            "send" => Some(fn_t(vec![p("value", g.1.clone(), false)], g.0.clone())),
            "throw" => Some(fn_t(vec![p("typ", TType::Unknown, false), p("val", TType::Unknown, true), p("tb", TType::Unknown, true)], g.0.clone())),
            "close" => Some(fn_t(vec![], TType::none())),
            _ => None,
        },
        TType::AsyncGenerator(g) => match attr
        {
            "asend" => Some(fn_t(vec![p("value", g.1.clone(), false)], TType::Awaitable(Box::new(g.0.clone())))),
            "athrow" => Some(fn_t(vec![p("typ", TType::Unknown, false), p("val", TType::Unknown, true), p("tb", TType::Unknown, true)], TType::Awaitable(Box::new(g.0.clone())))),
            "aclose" => Some(fn_t(vec![], TType::Awaitable(Box::new(TType::none())))),
            _ => None,
        },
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

fn mapping_method(k: &TType, v: &TType, attr: &str) -> Option<TType>
{
    match attr
    {
        "get" => Some(fn_t(vec![p("k", k.clone(), false), p("d", v.clone(), true)], make_union(vec![v.clone(), TType::none()]))),
        "keys" => Some(fn_t(vec![], TType::DictView(Box::new(k.clone())))),
        "values" => Some(fn_t(vec![], TType::DictView(Box::new(v.clone())))),
        "items" => Some(fn_t(vec![], TType::DictView(Box::new(TType::Tuple { elems: vec![k.clone(), v.clone()], variadic: false })))),
        _ => None,
    }
}

fn typed_dict_method(ty: &TType, shape: &TypedDictShape, attr: &str) -> Option<TType>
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
