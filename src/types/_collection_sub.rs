//! Subtyping rules for `Range`, `Iterable`, `Iterator`, `DictView`, `Awaitable`, and `Type`.

use crate::types::protocols::{async_iterable_elem, async_iterator_elem, iterable_elem, iterator_elem, mapping_kv, sequence_elem};
use crate::types::subtyping::{is_assignable_inner, TypeEnv, VisitedSet};
use crate::types::typesys::TType;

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
        (s, TType::Iterable(du)) => iterable_elem(s, env).is_some_and(|e| is_assignable_inner(&e, du, env, visited)),
        (s, TType::Sequence(de)) => sequence_elem(s, env).is_some_and(|e| is_assignable_inner(&e, de, env, visited)),
        (s, TType::Mapping(dkv)) => mapping_kv(s, env).is_some_and(|(sk, sv)|
            is_assignable_inner(&sk, &dkv.0, env, visited) && is_assignable_inner(&sv, &dkv.1, env, visited)
        ),
        (s, TType::Iterator(de)) => iterator_elem(s, env).is_some_and(|e| is_assignable_inner(&e, de, env, visited)),
        (s, TType::AsyncIterable(de)) => async_iterable_elem(s, env).is_some_and(|e| is_assignable_inner(&e, de, env, visited)),
        (s, TType::AsyncIterator(de)) => async_iterator_elem(s, env).is_some_and(|e| is_assignable_inner(&e, de, env, visited)),
        (TType::Generator(sg), TType::Generator(dg)) =>
            is_assignable_inner(&sg.0, &dg.0, env, visited)
                && is_assignable_inner(&dg.1, &sg.1, env, visited)
                && is_assignable_inner(&sg.2, &dg.2, env, visited),
        (TType::AsyncGenerator(sg), TType::AsyncGenerator(dg)) =>
            is_assignable_inner(&sg.0, &dg.0, env, visited)
                && is_assignable_inner(&dg.1, &sg.1, env, visited),
        (TType::DictView(se), TType::DictView(de)) => is_assignable_inner(se, de, env, visited),
        (TType::Awaitable(se), TType::Awaitable(de)) => is_assignable_inner(se, de, env, visited),
        (TType::Type(se), TType::Type(de)) => is_assignable_inner(se, de, env, visited),
        (TType::Class(sc), TType::Tuple { elems: de, variadic: dv }) =>
            crate::analysis::decls::namedtuple::namedtuple_elems(sc)
                .is_some_and(|se| tuple_assignable(&se, false, de, *dv, env, visited)),
        _ => false,
    }
}
