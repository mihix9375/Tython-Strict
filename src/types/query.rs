//! Pure, side-effect-free type query predicates shared across `types` and `analysis`.

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{LiteralVal, Primitive, TType};

/// Map a `LiteralVal` to its underlying primitive `TType`.
pub fn literal_primitive(val: &LiteralVal) -> TType
{
    match val
    {
        LiteralVal::Bool(_) => TType::bool(),
        LiteralVal::Int(_) => TType::int(),
        LiteralVal::Str(_) => TType::str(),
        LiteralVal::Bytes(_) => TType::bytes(),
    }
}

/// Widen `TType::Literal` to its underlying primitive type; leave other types unchanged.
pub fn widen_literal(ty: &TType) -> TType
{
    match ty
    {
        TType::Literal(val) => literal_primitive(val),
        other => other.clone(),
    }
}

/// Flatten nested `TType::Union` members into a linear vector.
pub fn flatten_union(ty: &TType) -> Vec<TType>
{
    match ty
    {
        TType::Union(ms) => ms.iter().flat_map(flatten_union).collect(),
        other => vec![other.clone()],
    }
}

/// Return `true` if `ty` is `None` or a `Union` containing `None`.
pub fn is_possibly_none(ty: &TType) -> bool
{
    matches!(ty, TType::Primitive(Primitive::None))
        || matches!(ty, TType::Union(ms) if ms.iter().any(is_possibly_none))
}

/// Return `true` if `ty` resolves to `unknown` or is a `Union` with any `unknown` member.
pub fn contains_unknown(ty: &TType, env: &TypeEnv) -> bool
{
    match resolve_type(ty, env)
    {
        TType::Unknown => true,
        TType::Union(ms) => ms.iter().any(|m| contains_unknown(m, env)),
        _ => false,
    }
}

/// Return `true` for strict arithmetic numeric primitives (`int` or `float`, excluding `bool`).
pub fn is_numeric(ty: &TType) -> bool
{
    matches!(ty, TType::Primitive(Primitive::Int | Primitive::Float))
}

/// Return `true` for orderable numeric primitives (`int`, `float`, or `bool`, preserving `#127`).
pub fn is_orderable_numeric(ty: &TType) -> bool
{
    matches!(ty, TType::Primitive(Primitive::Int | Primitive::Float | Primitive::Bool))
}

/// Return `true` if `ty` is `Never` or directly wraps `Never` inside a container/union.
pub fn contains_never(ty: &TType) -> bool
{
    match ty
    {
        TType::Never => true,
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::AsyncIterable(e) | TType::AsyncIterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => contains_never(e),
        TType::Generator(g) => contains_never(&g.0) || contains_never(&g.1) || contains_never(&g.2),
        TType::AsyncGenerator(g) => contains_never(&g.0) || contains_never(&g.1),
        TType::Dict(k, v) => contains_never(k) || contains_never(v),
        TType::Mapping(kv) => contains_never(&kv.0) || contains_never(&kv.1),
        TType::Tuple { elems, .. } | TType::Union(elems) => elems.iter().any(contains_never),
        _ => false,
    }
}
