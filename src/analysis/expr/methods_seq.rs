//! Built-in method signatures for sequence and set types (`list`, `set`, `Sequence`, `range`, `tuple`).

use crate::analysis::expr::methods_scalar::{fn_t, ko, p};
use crate::types::typesys::{make_union, TType};

/// Built-in methods available on `list[T]`.
pub(super) fn list_method(elem: &TType, attr: &str) -> Option<TType>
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

/// Built-in methods available on `set[T]`.
pub(super) fn set_method(elem: &TType, attr: &str) -> Option<TType>
{
    let e = elem.clone();
    let set_t = TType::Set(Box::new(e.clone()));
    let iter_t = TType::Iterable(Box::new(e.clone()));
    match attr
    {
        "add" | "remove" | "discard" => Some(fn_t(vec![p("x", e, false)], TType::none())),
        "pop" => Some(fn_t(vec![], e)),
        "clear" => Some(fn_t(vec![], TType::none())),
        "copy" => Some(fn_t(vec![], set_t)),
        "union" | "intersection" | "difference" | "symmetric_difference" =>
            Some(fn_t(vec![p("other", set_t.clone(), false)], set_t)),
        "issubset" | "issuperset" | "isdisjoint" =>
            Some(fn_t(vec![p("other", iter_t, false)], TType::bool())),
        _ => None,
    }
}

/// Built-in methods available on `Sequence[T]`.
pub(super) fn sequence_method(elem: &TType, attr: &str) -> Option<TType>
{
    match attr
    {
        "index" | "count" => Some(fn_t(vec![p("x", elem.clone(), false)], TType::int())),
        _ => None,
    }
}

/// Built-in methods available on `range`.
pub(super) fn range_method(attr: &str) -> Option<TType>
{
    match attr
    {
        "count" | "index" => Some(fn_t(vec![p("x", TType::int(), false)], TType::int())),
        _ => None,
    }
}

/// Built-in methods available on `tuple[...]`.
pub(super) fn tuple_method(elems: &[TType], attr: &str) -> Option<TType>
{
    let u = if elems.is_empty() { TType::Unknown } else { make_union(elems.to_vec()) };
    match attr
    {
        "count" | "index" => Some(fn_t(vec![p("x", u, false)], TType::int())),
        _ => None,
    }
}
