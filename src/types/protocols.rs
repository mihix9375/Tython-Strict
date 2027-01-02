//! Single-source-of-truth structural protocol extraction (`Iterable`, `Iterator`, `Sequence`, `Mapping`, `len`, `Callable`).

use crate::types::mro::collect_members_c3;
use crate::types::query::widen_literal;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FuncType, ParamKind, Primitive, TType};

/// Extract element type for `Iterator[T]`.
pub fn iterator_elem(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::Iterator(e) => Some(*e),
        TType::Generator(g) => Some(g.0.clone()),
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let b = collect_members_c3(&other, env, true, true, false);
            if b.methods.contains_key("__iter__") { b.methods.get("__next__").map(|m| (*m.ret).clone()) } else { None }
        }
        _ => None,
    }
}

/// Extract element type for `AsyncIterator[T]`.
pub fn async_iterator_elem(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::AsyncIterator(e) => Some(*e),
        TType::AsyncGenerator(g) => Some(g.0.clone()),
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let b = collect_members_c3(&other, env, true, true, false);
            if b.methods.contains_key("__aiter__")
            {
                let nr = resolve_type(&b.methods.get("__anext__")?.ret, env);
                return Some(match nr { TType::Awaitable(e) => *e, o => o });
            }
            None
        }
        _ => None,
    }
}

/// Extract element type for `AsyncIterable[T]`.
pub fn async_iterable_elem(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::AsyncIterable(e) | TType::AsyncIterator(e) => Some(*e),
        TType::AsyncGenerator(g) => Some(g.0.clone()),
        TType::Union(ms) =>
        {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms { out.push(async_iterable_elem(&m, env)?); }
            Some(make_union(out))
        }
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let b = collect_members_c3(&other, env, true, true, false);
            let ai = b.methods.get("__aiter__")?;
            async_iterator_elem(&ai.ret, env)
        }
        _ => None,
    }
}

/// Extract element type for `Sequence[T]`.
pub fn sequence_elem(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::TypeVar { bound: Some(b), .. } => sequence_elem(&b, env),
        TType::Range | TType::Primitive(Primitive::Bytes) => Some(TType::int()),
        TType::Primitive(Primitive::Str) => Some(TType::str()),
        TType::List(e) | TType::Sequence(e) => Some(*e),
        TType::Tuple { elems, .. } => Some(if elems.is_empty() { TType::Never } else { make_union(elems) }),
        TType::Class(c) => crate::analysis::decls::namedtuple::namedtuple_elems(&c)
            .map(|es| if es.is_empty() { TType::Never } else { make_union(es) }),
        _ => None,
    }
}

/// Extract `(key, value)` types for `Mapping[K, V]`.
pub fn mapping_kv(ty: &TType, env: &TypeEnv) -> Option<(TType, TType)>
{
    match resolve_type(ty, env)
    {
        TType::Never => Some((TType::Never, TType::Never)),
        TType::Dict(k, v) => Some((*k, *v)),
        TType::Mapping(kv) => Some(*kv),
        TType::TypedDict(td) =>
        {
            let v = if td.fields.is_empty() { TType::Never } else { make_union(td.fields.into_iter().map(|f| f.ty).collect()) };
            Some((TType::str(), v))
        }
        _ => None,
    }
}

/// Extract element type for `Iterable[T]` (consistent across subtyping, loops, comprehensions, and generics).
pub fn iterable_elem(ty: &TType, env: &TypeEnv) -> Option<TType>
{
    let mut seen = Vec::new();
    iterable_elem_inner(ty, env, &mut seen)
}

fn iterable_elem_inner(ty: &TType, env: &TypeEnv, seen: &mut Vec<String>) -> Option<TType>
{
    if let TType::TypeRef(r) = ty { if seen.contains(r) { return None; } seen.push(r.clone()); }
    match widen_literal(&resolve_type(ty, env))
    {
        TType::Never => Some(TType::Never),
        TType::TypeVar { bound: Some(b), .. } => iterable_elem_inner(&b, env, seen),
        TType::Range | TType::Primitive(Primitive::Bytes) => Some(TType::int()),
        TType::Primitive(Primitive::Str) | TType::TypedDict(_) => Some(TType::str()),
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::DictView(e) | TType::Dict(e, _) => Some(*e),
        TType::Generator(g) => Some(g.0.clone()),
        TType::Mapping(kv) => Some(kv.0),
        TType::Tuple { elems, .. } => Some(if elems.is_empty() { TType::Never } else { make_union(elems) }),
        TType::Union(ms) =>
        {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms { out.push(iterable_elem_inner(&m, env, seen)?); }
            Some(make_union(out))
        }
        TType::Type(inner) => match resolve_type(&inner, env)
        {
            TType::Class(ec) if ec.enum_members.is_some() => Some(TType::Class(ec)),
            _ => None,
        },
        TType::Class(c) if c.is_enum_flag => Some(TType::Class(c)),
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let b = collect_members_c3(&other, env, true, true, false);
            let iter_m = b.methods.get("__iter__")?;
            match resolve_type(&iter_m.ret, env)
            {
                TType::Iterator(e) | TType::Iterable(e) | TType::List(e) | TType::Set(e)
                | TType::Sequence(e) | TType::DictView(e) => Some(*e),
                TType::Generator(g) => Some(g.0.clone()),
                it @ (TType::Class(_) | TType::Interface(_)) =>
                {
                    let ib = collect_members_c3(&it, env, true, true, false);
                    ib.methods.get("__next__").map(|nm| (*nm.ret).clone())
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Return `true` if `ty` supports `len()` structurally (primitives, containers, or valid `__len__`).
pub fn has_len_protocol(ty: &TType, env: &TypeEnv) -> bool
{
    match widen_literal(&resolve_type(ty, env))
    {
        TType::TypeVar { bound: Some(b), .. } => has_len_protocol(&b, env),
        TType::Class(c) if c.is_enum_flag => true,
        TType::Type(inner) if matches!(resolve_type(&inner, env), TType::Class(c) if c.enum_members.is_some()) => true,
        TType::Never | TType::List(_) | TType::Set(_) | TType::Sequence(_) | TType::Dict(_, _)
        | TType::Mapping(_) | TType::Tuple { .. } | TType::TypedDict(_) | TType::Range
        | TType::DictView(_) | TType::Primitive(Primitive::Str | Primitive::Bytes) => true,
        TType::Union(ms) => !ms.is_empty() && ms.iter().all(|m| has_len_protocol(m, env)),
        c @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let b = collect_members_c3(&c, env, true, true, false);
            b.methods.get("__len__").is_some_and(|m|
            {
                let s = strip_self_for(m, b.static_methods.contains("__len__"));
                let min_req = s.params.iter().filter(|p| !p.has_default && matches!(p.kind, ParamKind::PosOnly | ParamKind::PosOrKw)).count();
                let req_kw = s.params.iter().any(|p| !p.has_default && p.kind == ParamKind::KwOnly);
                (s.any_params || (min_req == 0 && !req_kw)) && crate::types::subtyping::is_assignable(&s.ret, &TType::int(), env)
            })
        }
        _ => false,
    }
}

/// Extract callable signature for `Func` or nominal types with public `__call__`.
pub fn callable_sig(ty: &TType, env: &TypeEnv) -> Option<FuncType>
{
    match resolve_type(ty, env)
    {
        TType::Func(f) => Some(f),
        other @ (TType::Class(_) | TType::Interface(_)) => { let b = collect_members_c3(&other, env, true, true, false); Some(strip_self_for(b.methods.get("__call__")?, b.static_methods.contains("__call__"))) }
        _ => None,
    }
}
