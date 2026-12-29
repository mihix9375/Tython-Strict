//! Human-readable formatting for Tython static types.

use crate::types::typesys::{display_type_ref, LiteralVal, Primitive, TType};

/// Format a `TType` into a concise human-readable diagnostic string.
pub fn format_type(ty: &TType) -> String
{
    match ty
    {
        TType::Primitive(p) => match p
        {
            Primitive::Int => "int".to_string(),
            Primitive::Float => "float".to_string(),
            Primitive::Str => "str".to_string(),
            Primitive::Bool => "bool".to_string(),
            Primitive::Bytes => "bytes".to_string(),
            Primitive::None => "None".to_string(),
        },
        TType::Unknown => "unknown".to_string(),
        TType::Never => "never".to_string(),
        TType::Literal(v) => match v
        {
            LiteralVal::Bool(true) => "Literal[True]".to_string(),
            LiteralVal::Bool(false) => "Literal[False]".to_string(),
            LiteralVal::Int(n) => format!("Literal[{n}]"),
            LiteralVal::Str(s) => format!("Literal[{s:?}]"),
            LiteralVal::Bytes(b) => format!("Literal[b{b:?}]"),
        },
        TType::TypeVar { name, .. } => name.clone(),
        TType::TypeRef(name) => display_type_ref(name).to_string(),
        TType::GenericRef(b) => format!("{}[{}]", display_type_ref(&b.0), b.1.iter().map(format_type).collect::<Vec<_>>().join(", ")),
        TType::List(e) => format!("list[{}]", format_type(e)),
        TType::Set(e) => format!("set[{}]", format_type(e)),
        TType::Sequence(e) => format!("Sequence[{}]", format_type(e)),
        TType::Dict(k, v) => format!("dict[{}, {}]", format_type(k), format_type(v)),
        TType::Mapping(kv) => format!("Mapping[{}, {}]", format_type(&kv.0), format_type(&kv.1)),
        TType::Range => "range".to_string(),
        TType::Iterable(e) => format!("Iterable[{}]", format_type(e)),
        TType::Iterator(e) => format!("Iterator[{}]", format_type(e)),
        TType::DictView(e) => format!("DictView[{}]", format_type(e)),
        TType::Awaitable(e) => format!("Awaitable[{}]", format_type(e)),
        TType::Type(e) => format!("type[{}]", format_type(e)),
        TType::Tuple { elems, variadic } =>
        {
            let inner: Vec<String> = elems.iter().map(format_type).collect();
            if *variadic { format!("tuple[{}, ...]", inner.join(", ")) }
            else { format!("tuple[{}]", inner.join(", ")) }
        }
        TType::Union(members) =>
        {
            let parts: Vec<String> = members.iter().map(format_type).collect();
            parts.join(" | ")
        }
        TType::TypedDict(shape) =>
        {
            if let Some(name) = &shape.name { return name.clone(); }
            let parts: Vec<String> = shape.fields.iter().map(|f|
            {
                let opt = if f.required { "" } else { "?" };
                format!("{:?}{}: {}", f.name, opt, format_type(&f.ty))
            }).collect();
            format!("{{ {} }}", parts.join(", "))
        }
        TType::Func(fn_t) =>
        {
            let ret_s = if fn_t.is_async { format!("Awaitable[{}]", format_type(&fn_t.ret)) }
            else { format_type(&fn_t.ret) };
            if fn_t.any_params { return format!("Callable[..., {ret_s}]"); }
            let args: Vec<String> = fn_t.params.iter().map(|p| format_type(&p.ty)).collect();
            format!("Callable[[{}], {ret_s}]", args.join(", "))
        }
        TType::Interface(i) => i.name.clone(),
        TType::Class(c) =>
        {
            if c.type_args.is_empty() { c.name.clone() }
            else { format!("{}[{}]", c.name, c.type_args.iter().map(format_type).collect::<Vec<_>>().join(", ")) }
        }
        TType::Module(m) => format!("module {:?}", m.name),
        TType::Super(name) => format!("super[{}]", display_type_ref(name)),
    }
}
