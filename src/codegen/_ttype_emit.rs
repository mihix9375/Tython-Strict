//! Inferred `TType` annotation emission helpers for `TypeEmitContext`.

use crate::codegen::_py_repr::{prim_name, py_repr_literal};
use crate::codegen::type_emit::TypeEmitContext;
use crate::types::TType;

pub(super) fn emit_ttype_inner(ctx: &mut TypeEmitContext<'_>, t: &TType) -> Option<String>
{
    match t
    {
        TType::Unknown | TType::Never | TType::Module(_) | TType::Super(_) => None,
        TType::Primitive(p) => Some(prim_name(*p).to_string()),
        TType::Range => Some("range".to_string()),
        TType::Literal(v) =>
        {
            ctx.needed_typing.insert("Literal".into());
            Some(format!("{}[{}]", ctx.typing_sym("Literal"), py_repr_literal(v)))
        }
        TType::TypeVar { name, .. } | TType::TypeRef(name) => Some(name.clone()),
        TType::GenericRef(b) =>
        {
            let args: Vec<String> = b.1.iter().map(|a| elem_or_obj(ctx, a)).collect();
            Some(format!("{}[{}]", b.0, args.join(", ")))
        }
        TType::Interface(i) => Some(i.name.clone()),
        TType::Class(c) =>
        {
            if c.type_args.is_empty() { Some(c.name.clone()) }
            else
            {
                let args: Vec<String> = c.type_args.iter().map(|a| elem_or_obj(ctx, a)).collect();
                Some(format!("{}[{}]", c.name, args.join(", ")))
            }
        }
        TType::List(e) => Some(format!("list[{}]", elem_or_obj(ctx, e))),
        TType::Set(e) => Some(format!("set[{}]", elem_or_obj(ctx, e))),
        TType::Dict(k, v) => Some(format!("dict[{}, {}]", elem_or_obj(ctx, k), elem_or_obj(ctx, v))),
        TType::Sequence(e) =>
        {
            ctx.needed_abc.insert("Sequence".into());
            Some(format!("{}[{}]", ctx.abc_sym("Sequence"), elem_or_obj(ctx, e)))
        }
        TType::Mapping(kv) =>
        {
            ctx.needed_abc.insert("Mapping".into());
            Some(format!("{}[{}, {}]", ctx.abc_sym("Mapping"), elem_or_obj(ctx, &kv.0), elem_or_obj(ctx, &kv.1)))
        }
        TType::Iterable(e) | TType::DictView(e) =>
        {
            ctx.needed_abc.insert("Iterable".into());
            Some(format!("{}[{}]", ctx.abc_sym("Iterable"), elem_or_obj(ctx, e)))
        }
        TType::Iterator(e) =>
        {
            ctx.needed_abc.insert("Iterator".into());
            Some(format!("{}[{}]", ctx.abc_sym("Iterator"), elem_or_obj(ctx, e)))
        }
        TType::Awaitable(e) =>
        {
            ctx.needed_abc.insert("Awaitable".into());
            Some(format!("{}[{}]", ctx.abc_sym("Awaitable"), elem_or_obj(ctx, e)))
        }
        TType::Type(e) => Some(format!("type[{}]", elem_or_obj(ctx, e))),
        TType::Tuple { elems, variadic } => Some(emit_tuple_ttype(ctx, elems, *variadic)),
        TType::Union(members) => Some(emit_union_ttype(ctx, members)),
        TType::TypedDict(shape) => shape.name.clone(),
        TType::Func(fn_t) =>
        {
            ctx.needed_abc.insert("Callable".into());
            let raw_ret = elem_or_obj(ctx, &fn_t.ret);
            let ret = if fn_t.is_async
            {
                ctx.needed_abc.insert("Awaitable".into());
                format!("{}[{raw_ret}]", ctx.abc_sym("Awaitable"))
            }
            else { raw_ret };
            if fn_t.any_params { Some(format!("{}[..., {ret}]", ctx.abc_sym("Callable"))) }
            else
            {
                let args: Vec<String> = fn_t.params.iter().map(|p| elem_or_obj(ctx, &p.ty)).collect();
                Some(format!("{}[[{}], {ret}]", ctx.abc_sym("Callable"), args.join(", ")))
            }
        }
    }
}

fn elem_or_obj(ctx: &mut TypeEmitContext<'_>, t: &TType) -> String
{
    ctx.emit_ttype(t).unwrap_or_else(|| "object".into())
}

fn emit_tuple_ttype(ctx: &mut TypeEmitContext<'_>, elems: &[TType], variadic: bool) -> String
{
    if variadic
    {
        let e = elems.first().and_then(|x| ctx.emit_ttype(x)).unwrap_or_else(|| "object".into());
        return format!("tuple[{e}, ...]");
    }
    if elems.is_empty() { return "tuple[()]".to_string(); }
    let inner: Vec<String> = elems.iter().map(|e| elem_or_obj(ctx, e)).collect();
    format!("tuple[{}]", inner.join(", "))
}

fn emit_union_ttype(ctx: &mut TypeEmitContext<'_>, members: &[TType]) -> String
{
    if !members.is_empty() && members.iter().all(|m| matches!(m, TType::Literal(_)))
    {
        ctx.needed_typing.insert("Literal".into());
        let vals: Vec<String> = members.iter()
            .filter_map(|m| if let TType::Literal(v) = m { Some(py_repr_literal(v)) } else { None })
            .collect();
        return format!("{}[{}]", ctx.typing_sym("Literal"), vals.join(", "));
    }
    members.iter().map(|m| elem_or_obj(ctx, m)).collect::<Vec<_>>().join(" | ")
}

pub(super) fn builtin_alias(name: &str) -> Option<&'static str>
{
    match name
    {
        "List" | "typing.List" => Some("list"),
        "Dict" | "typing.Dict" => Some("dict"),
        "Set" | "typing.Set" => Some("set"),
        "Tuple" | "typing.Tuple" => Some("tuple"),
        "Type" | "typing.Type" => Some("type"),
        _ => None,
    }
}

pub(super) fn typing_direct(name: &str) -> Option<&'static str>
{
    match name
    {
        "Any" | "typing.Any" => Some("Any"),
        "Final" | "typing.Final" => Some("Final"),
        "Protocol" | "typing.Protocol" => Some("Protocol"),
        "TypedDict" | "typing.TypedDict" => Some("TypedDict"),
        "ClassVar" | "typing.ClassVar" => Some("ClassVar"),
        "Self" | "typing.Self" => Some("Self"),
        _ => None,
    }
}

pub(super) fn abc_direct(name: &str) -> Option<&'static str>
{
    match name
    {
        "Callable" | "collections.abc.Callable" | "typing.Callable" => Some("Callable"),
        "Iterable" | "collections.abc.Iterable" | "typing.Iterable" => Some("Iterable"),
        "Iterator" | "collections.abc.Iterator" | "typing.Iterator" => Some("Iterator"),
        "Awaitable" | "collections.abc.Awaitable" | "typing.Awaitable" => Some("Awaitable"),
        "Sequence" | "collections.abc.Sequence" | "typing.Sequence" => Some("Sequence"),
        "Mapping" | "collections.abc.Mapping" | "typing.Mapping" => Some("Mapping"),
        _ => None,
    }
}
