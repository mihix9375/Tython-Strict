//! Inferred `TType` annotation emission helpers for `TypeEmitContext`.

use crate::codegen::_py_repr::{prim_name, py_repr_literal};
use crate::codegen::type_emit::TypeEmitContext;
use crate::types::{Primitive, TType};

fn name_in_scope(ctx: &TypeEmitContext<'_>, name: &str) -> bool
{
    !ctx.scope_tracked || ctx.has_star_import || ctx.in_scope_names.contains(name)
        || ctx.active_type_params.iter().any(|tp| tp == name)
        || ctx.shape_defs.iter().any(|(n, _)| n == name)
}

fn ref_name_in_scope(ctx: &TypeEmitContext<'_>, name: &str) -> Option<String>
{
    let short = crate::types::display_type_ref(name);
    if !name_in_scope(ctx, short) { return None; }
    if crate::types::is_internal_type_key(name)
    {
        let local_t = ctx.type_env.get(short)?;
        let same = match (local_t, ctx.type_env.get(name))
        {
            (TType::Class(a), Some(TType::Class(b))) => a.def_id == b.def_id,
            (TType::TypeRef(r), _) => r == name,
            (_, Some(other)) => local_t == other,
            (_, None) => false,
        };
        if !same { return None; }
    }
    Some(short.to_string())
}

fn union_eq(a: &[TType], b: &[TType]) -> bool
{
    a.len() == b.len() && a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

fn find_alias(ctx: &TypeEmitContext<'_>, members: &[TType]) -> Option<String>
{
    if !ctx.scope_tracked { return None; }
    ctx.in_scope_names.iter().find(|n| matches!(ctx.type_env.get(*n), Some(TType::Union(vs)) if union_eq(vs, members))).cloned()
}

pub(super) fn emit_ttype_inner(ctx: &mut TypeEmitContext<'_>, t: &TType) -> Option<String>
{
    match t
    {
        TType::Unknown | TType::Never | TType::Error | TType::Module(_) | TType::Super(_) => None,
        TType::Primitive(p) => Some(prim_name(*p).to_string()),
        TType::Range => Some("range".to_string()),
        TType::Literal(v) =>
        {
            ctx.needed_typing.insert("Literal".into());
            Some(format!("{}[{}]", ctx.typing_sym("Literal"), py_repr_literal(v)))
        }
        TType::TypeVar { name, .. } => name_in_scope(ctx, name).then(|| name.clone()),
        TType::TypeRef(name) => ref_name_in_scope(ctx, name),
        TType::GenericRef(b) =>
        {
            let head = ref_name_in_scope(ctx, &b.0)?;
            let args: Option<Vec<String>> = b.1.iter().map(|a| elem_checked(ctx, a)).collect();
            Some(format!("{head}[{}]", args?.join(", ")))
        }
        TType::Interface(i) => name_in_scope(ctx, &i.name).then(|| i.name.clone()),
        TType::Class(c) =>
        {
            if !name_in_scope(ctx, &c.name) { return None; }
            match ctx.type_env.get(&c.name)
            {
                Some(TType::Class(sc)) if sc.def_id != c.def_id => return None,
                Some(TType::Union(vs)) if !vs.iter().any(|v| matches!(crate::types::resolve_type(v, ctx.type_env), TType::Class(sc) if sc.def_id == c.def_id)) => return None,
                _ => {}
            }
            if c.type_args.is_empty() { Some(c.name.clone()) }
            else
            {
                let args: Option<Vec<String>> = c.type_args.iter().map(|a| elem_checked(ctx, a)).collect();
                Some(format!("{}[{}]", c.name, args?.join(", ")))
            }
        }
        TType::List(e) => Some(format!("list[{}]", elem_checked(ctx, e)?)),
        TType::Set(e) => Some(format!("set[{}]", elem_checked(ctx, e)?)),
        TType::Dict(k, v) => Some(format!("dict[{}, {}]", elem_checked(ctx, k)?, elem_checked(ctx, v)?)),
        TType::Sequence(e) => { ctx.needed_abc.insert("Sequence".into()); Some(format!("{}[{}]", ctx.abc_sym("Sequence"), elem_checked(ctx, e)?)) }
        TType::Mapping(kv) => { ctx.needed_abc.insert("Mapping".into()); Some(format!("{}[{}, {}]", ctx.abc_sym("Mapping"), elem_checked(ctx, &kv.0)?, elem_checked(ctx, &kv.1)?)) }
        TType::Iterable(e) | TType::DictView(e) => { ctx.needed_abc.insert("Iterable".into()); Some(format!("{}[{}]", ctx.abc_sym("Iterable"), elem_checked(ctx, e)?)) }
        TType::Iterator(e) => { ctx.needed_abc.insert("Iterator".into()); Some(format!("{}[{}]", ctx.abc_sym("Iterator"), elem_checked(ctx, e)?)) }
        TType::AsyncIterable(e) => { ctx.needed_abc.insert("AsyncIterable".into()); Some(format!("{}[{}]", ctx.abc_sym("AsyncIterable"), elem_checked(ctx, e)?)) }
        TType::AsyncIterator(e) => { ctx.needed_abc.insert("AsyncIterator".into()); Some(format!("{}[{}]", ctx.abc_sym("AsyncIterator"), elem_checked(ctx, e)?)) }
        TType::Generator(g) => { ctx.needed_abc.insert("Generator".into()); Some(format!("{}[{}, {}, {}]", ctx.abc_sym("Generator"), elem_checked(ctx, &g.0)?, elem_checked(ctx, &g.1)?, elem_checked(ctx, &g.2)?)) }
        TType::AsyncGenerator(g) => { ctx.needed_abc.insert("AsyncGenerator".into()); Some(format!("{}[{}, {}]", ctx.abc_sym("AsyncGenerator"), elem_checked(ctx, &g.0)?, elem_checked(ctx, &g.1)?)) }
        TType::Awaitable(e) => { ctx.needed_abc.insert("Awaitable".into()); Some(format!("{}[{}]", ctx.abc_sym("Awaitable"), elem_checked(ctx, e)?)) }
        TType::TypeGuard(e) => { ctx.needed_typing.insert("TypeGuard".into()); Some(format!("{}[{}]", ctx.typing_sym("TypeGuard"), elem_checked(ctx, e)?)) }
        TType::TypeIs(e) => { ctx.needed_typing.insert("TypeIs".into()); Some(format!("{}[{}]", ctx.typing_sym("TypeIs"), elem_checked(ctx, e)?)) }
        TType::Type(e) => Some(format!("type[{}]", elem_checked(ctx, e)?)),
        TType::Tuple { elems, variadic } => emit_tuple_ttype(ctx, elems, *variadic),
        TType::Union(members) => emit_union_ttype(ctx, members),
        TType::TypedDict(shape) => shape.name.as_ref().filter(|n| name_in_scope(ctx, n)).cloned(),
        TType::Func(fn_t) =>
        {
            ctx.needed_abc.insert("Callable".into());
            let raw_ret = elem_checked(ctx, &fn_t.ret)?;
            let ret = if fn_t.is_async { ctx.needed_abc.insert("Awaitable".into()); format!("{}[{raw_ret}]", ctx.abc_sym("Awaitable")) } else { raw_ret };
            if fn_t.any_params { Some(format!("{}[..., {ret}]", ctx.abc_sym("Callable"))) }
            else
            {
                let args: Option<Vec<String>> = fn_t.params.iter().map(|p| elem_checked(ctx, &p.ty)).collect();
                Some(format!("{}[[{}], {ret}]", ctx.abc_sym("Callable"), args?.join(", ")))
            }
        }
    }
}

fn elem_checked(ctx: &mut TypeEmitContext<'_>, t: &TType) -> Option<String>
{
    if matches!(t, TType::Unknown | TType::Never | TType::Error | TType::Module(_) | TType::Super(_)) { return Some("object".into()); }
    ctx.emit_ttype(t)
}

fn emit_tuple_ttype(ctx: &mut TypeEmitContext<'_>, elems: &[TType], variadic: bool) -> Option<String>
{
    if variadic { let e = match elems.first() { Some(x) => elem_checked(ctx, x)?, None => "object".into() }; return Some(format!("tuple[{e}, ...]")); }
    if elems.is_empty() { return Some("tuple[()]".to_string()); }
    let inner: Option<Vec<String>> = elems.iter().map(|e| elem_checked(ctx, e)).collect();
    Some(format!("tuple[{}]", inner?.join(", ")))
}

fn emit_union_ttype(ctx: &mut TypeEmitContext<'_>, members: &[TType]) -> Option<String>
{
    if !members.is_empty() && members.iter().all(|m| matches!(m, TType::Literal(_)))
    {
        ctx.needed_typing.insert("Literal".into());
        let vals: Vec<String> = members.iter()
            .filter_map(|m| if let TType::Literal(v) = m { Some(py_repr_literal(v)) } else { None })
            .collect();
        return Some(format!("{}[{}]", ctx.typing_sym("Literal"), vals.join(", ")));
    }
    if let Some(alias) = find_alias(ctx, members) { return Some(alias); }
    let has_none = members.iter().any(|m| matches!(m, TType::Primitive(Primitive::None)));
    if has_none
    {
        let non_none: Vec<TType> = members.iter().filter(|m| !matches!(m, TType::Primitive(Primitive::None))).cloned().collect();
        if non_none.len() >= 2 { if let Some(alias) = find_alias(ctx, &non_none) { return Some(format!("{alias} | None")); } }
    }
    let mut parts: Vec<String> = Vec::new();
    for m in members { let s = elem_checked(ctx, m)?; if !parts.contains(&s) { parts.push(s); } }
    Some(parts.join(" | "))
}

pub(super) fn builtin_alias(name: &str) -> Option<&'static str>
{
    match name
    {
        "List" | "typing.List" => Some("list"),
        "Dict" | "typing.Dict" => Some("dict"),
        "Set" | "typing.Set" => Some("set"),
        "FrozenSet" | "typing.FrozenSet" => Some("frozenset"),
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
        "AsyncIterable" | "collections.abc.AsyncIterable" | "typing.AsyncIterable" => Some("AsyncIterable"),
        "AsyncIterator" | "collections.abc.AsyncIterator" | "typing.AsyncIterator" => Some("AsyncIterator"),
        "Generator" | "collections.abc.Generator" | "typing.Generator" => Some("Generator"),
        "AsyncGenerator" | "collections.abc.AsyncGenerator" | "typing.AsyncGenerator" => Some("AsyncGenerator"),
        "Awaitable" | "collections.abc.Awaitable" | "typing.Awaitable" => Some("Awaitable"),
        "Sequence" | "collections.abc.Sequence" | "typing.Sequence" => Some("Sequence"),
        "MutableSequence" | "collections.abc.MutableSequence" | "typing.MutableSequence" => Some("MutableSequence"),
        "Mapping" | "collections.abc.Mapping" | "typing.Mapping" => Some("Mapping"),
        "MutableMapping" | "collections.abc.MutableMapping" | "typing.MutableMapping" => Some("MutableMapping"),
        _ => None,
    }
}
