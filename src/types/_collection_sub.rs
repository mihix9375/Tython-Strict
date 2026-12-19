//! Subtyping rules for `Range`, `Iterable`, `Iterator`, `DictView`, `Awaitable`, and `Type`.

use crate::types::subtyping::{is_assignable_inner, TypeEnv, VisitedSet};
use crate::types::typesys::{Primitive, TType};

/// Check fixed and variadic tuple assignability.
pub fn tuple_assignable(
    s_elems: &[TType],
    s_var: bool,
    d_elems: &[TType],
    d_var: bool,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    if s_var && d_var
    {
        return s_elems.len() == 1
            && d_elems.len() == 1
            && is_assignable_inner(&s_elems[0], &d_elems[0], env, visited);
    }
    if !s_var && d_var
    {
        return d_elems.len() == 1
            && s_elems.iter().all(|s| is_assignable_inner(s, &d_elems[0], env, visited));
    }
    if s_var { return false; }
    s_elems.len() == d_elems.len()
        && s_elems.iter().zip(d_elems.iter()).all(|(s, d)| is_assignable_inner(s, d, env, visited))
}

/// Check assignability for protocol-like collections, `Awaitable[T]`, and `type[T]`.
pub(crate) fn collection_assignable(
    src: &TType,
    dst: &TType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    match (src, dst)
    {
        (TType::Range, TType::Range) => true,
        (s, TType::Iterable(du)) => iterable_elem_assignable(s, du, env, visited),
        (s, TType::Sequence(de)) => sequence_elem_assignable(s, de, env, visited),
        (s, TType::Mapping(dkv)) => mapping_assignable(s, &dkv.0, &dkv.1, env, visited),
        (TType::Iterator(se), TType::Iterator(de)) => is_assignable_inner(se, de, env, visited),
        (s @ (TType::Class(_) | TType::Interface(_)), TType::Iterator(de)) =>
        {
            let (_, ms, _) = crate::types::struct_sub::collect_public_members_full(s, env, &mut std::collections::BTreeSet::new());
            ms.contains_key("__iter__") && ms.get("__next__").is_some_and(|nm| is_assignable_inner(&nm.ret, de, env, visited))
        }
        (TType::DictView(se), TType::DictView(de)) => is_assignable_inner(se, de, env, visited),
        (TType::Awaitable(se), TType::Awaitable(de)) => is_assignable_inner(se, de, env, visited),
        (TType::Type(se), TType::Type(de)) => is_assignable_inner(se, de, env, visited),
        _ => false,
    }
}

fn sequence_elem_assignable(
    src: &TType,
    dst_elem: &TType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    match src
    {
        TType::Range | TType::Primitive(Primitive::Bytes) => is_assignable_inner(&TType::int(), dst_elem, env, visited),
        TType::Primitive(Primitive::Str) => is_assignable_inner(&TType::str(), dst_elem, env, visited),
        TType::List(se) | TType::Sequence(se) => is_assignable_inner(se, dst_elem, env, visited),
        TType::Tuple { elems, .. } => elems.iter().all(|e| is_assignable_inner(e, dst_elem, env, visited)),
        _ => false,
    }
}

fn mapping_assignable(
    src: &TType,
    dst_k: &TType,
    dst_v: &TType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    match src
    {
        TType::Dict(sk, sv) =>
        {
            if matches!(sk.as_ref(), TType::Never) && matches!(sv.as_ref(), TType::Never) { return true; }
            is_assignable_inner(sk, dst_k, env, visited) && is_assignable_inner(sv, dst_v, env, visited)
        }
        TType::Mapping(skv) =>
        {
            is_assignable_inner(&skv.0, dst_k, env, visited) && is_assignable_inner(&skv.1, dst_v, env, visited)
        }
        TType::TypedDict(td) =>
        {
            is_assignable_inner(&TType::str(), dst_k, env, visited)
                && td.fields.iter().all(|f| is_assignable_inner(&f.ty, dst_v, env, visited))
        }
        _ => false,
    }
}

fn iterable_elem_assignable(
    src: &TType,
    dst_elem: &TType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    match src
    {
        TType::Range | TType::Primitive(Primitive::Bytes) =>
        {
            is_assignable_inner(&TType::int(), dst_elem, env, visited)
        }
        TType::Primitive(Primitive::Str) | TType::TypedDict(_) =>
        {
            is_assignable_inner(&TType::str(), dst_elem, env, visited)
        }
        TType::List(se)
        | TType::Set(se)
        | TType::Sequence(se)
        | TType::Dict(se, _)
        | TType::Iterator(se)
        | TType::DictView(se)
        | TType::Iterable(se) => is_assignable_inner(se, dst_elem, env, visited),
        TType::Mapping(skv) => is_assignable_inner(&skv.0, dst_elem, env, visited),
        TType::Tuple { elems, .. } =>
        {
            elems.iter().all(|e| is_assignable_inner(e, dst_elem, env, visited))
        }
        other @ (TType::Class(_) | TType::Interface(_)) =>
        {
            let (_, ms, _) = crate::types::struct_sub::collect_public_members_full(other, env, &mut std::collections::BTreeSet::new());
            let Some(iter_m) = ms.get("__iter__") else { return false; };
            match crate::types::subtyping::resolve_type(&iter_m.ret, env)
            {
                TType::Iterator(e) | TType::Iterable(e) | TType::List(e) | TType::Set(e)
                | TType::Sequence(e) | TType::DictView(e) => is_assignable_inner(&e, dst_elem, env, visited),
                it @ (TType::Class(_) | TType::Interface(_)) =>
                {
                    let (_, ims, _) = crate::types::struct_sub::collect_public_members_full(&it, env, &mut std::collections::BTreeSet::new());
                    ims.get("__next__").is_some_and(|nm| is_assignable_inner(&nm.ret, dst_elem, env, visited))
                }
                _ => false,
            }
        }
        _ => false,
    }
}
