//! Inferred `TType` annotation emission helpers for `TypeEmitContext`.

use crate::codegen::_py_repr::{prim_name, py_repr_literal};
use crate::codegen::type_emit::TypeEmitContext;
use crate::types::TType;

pub(super) fn emit_ttype_inner(ctx: &mut TypeEmitContext<'_>, t: &TType) -> Option<String>
{
    match t
    {
        TType::Unknown | TType::Never | TType::Module(_) => None,
        TType::Primitive(p) => Some(prim_name(*p).to_string()),
        TType::Literal(v) =>
        {
            ctx.needed_typing.insert("Literal".into());
            Some(format!("Literal[{}]", py_repr_literal(v)))
        }
        TType::TypeVar { name, .. } | TType::TypeRef(name) => Some(name.clone()),
        TType::Interface(i) => Some(i.name.clone()),
        TType::Class(c) => Some(c.name.clone()),
        TType::List(e) => Some(format!("list[{}]", ctx.emit_ttype(e).unwrap_or_else(|| "object".into()))),
        TType::Set(e) => Some(format!("set[{}]", ctx.emit_ttype(e).unwrap_or_else(|| "object".into()))),
        TType::Dict(k, v) =>
        {
            let ks = ctx.emit_ttype(k).unwrap_or_else(|| "object".into());
            let vs = ctx.emit_ttype(v).unwrap_or_else(|| "object".into());
            Some(format!("dict[{ks}, {vs}]"))
        }
        TType::Tuple { elems, variadic } => Some(emit_tuple_ttype(ctx, elems, *variadic)),
        TType::Union(members) => Some(emit_union_ttype(ctx, members)),
        TType::TypedDict(shape) => shape.name.clone(),
        TType::Func(fn_t) =>
        {
            ctx.needed_abc.insert("Callable".into());
            let args: Vec<String> = fn_t.params.iter()
                .map(|p| ctx.emit_ttype(&p.ty).unwrap_or_else(|| "object".into()))
                .collect();
            let ret = ctx.emit_ttype(&fn_t.ret).unwrap_or_else(|| "object".into());
            Some(format!("Callable[[{}], {ret}]", args.join(", ")))
        }
    }
}

fn emit_tuple_ttype(ctx: &mut TypeEmitContext<'_>, elems: &[TType], variadic: bool) -> String
{
    if variadic
    {
        let e = elems.first().and_then(|x| ctx.emit_ttype(x)).unwrap_or_else(|| "object".into());
        return format!("tuple[{e}, ...]");
    }
    if elems.is_empty() { return "tuple[()]".to_string(); }
    let inner: Vec<String> = elems.iter()
        .map(|e| ctx.emit_ttype(e).unwrap_or_else(|| "object".into()))
        .collect();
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
        return format!("Literal[{}]", vals.join(", "));
    }
    members.iter().map(|m| ctx.emit_ttype(m).unwrap_or_else(|| "object".into()))
        .collect::<Vec<_>>().join(" | ")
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
