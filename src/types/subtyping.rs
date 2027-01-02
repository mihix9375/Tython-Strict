//! Subtyping rules and type resolution for Tython.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::types::_collection_sub::collection_assignable;
use crate::types::protocols::callable_sig;
use crate::types::query::literal_primitive;
use crate::types::struct_sub::{
    fields_assignable, func_assignable, interface_assignable, is_subclass, tuple_assignable,
};
use crate::types::typesys::{make_union, Primitive, TType};

pub type TypeEnv = HashMap<String, TType>;
pub type VisitedSet = HashSet<(String, String)>;

/// Resolve `TypeRef` chains against `env` while guarding against recursive cycles.
pub fn resolve_type(ty: &TType, env: &TypeEnv) -> TType
{
    let mut seen = BTreeSet::new();
    resolve_type_rec(ty, env, &mut seen)
}

fn resolve_type_rec(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> TType
{
    match ty
    {
        TType::TypeRef(name) =>
        {
            if name == "object" { return TType::Unknown; }
            if let Some(target) = env.get(name)
            {
                if seen.insert(name.clone()) { return resolve_type_rec(target, env, seen); }
            }
        }
        TType::GenericRef(b) =>
        {
            if let Some(target) = env.get(&b.0)
            {
                if seen.insert(b.0.clone())
                {
                    let base = resolve_type_rec(target, env, seen);
                    if let Some(inst) = crate::types::subst::apply_generic_args(&base, &b.1) { return inst; }
                    return base;
                }
            }
        }
        _ => {}
    }
    ty.clone()
}

/// Remove or isolate `None` from a type or `Union`.
pub fn narrow_none(ty: &TType, keep_none: bool) -> TType
{
    match ty
    {
        TType::Primitive(Primitive::None) => if keep_none { TType::none() } else { TType::Never },
        TType::Union(members) =>
        {
            if keep_none
            {
                return if members.iter().any(|m| matches!(m, TType::Primitive(Primitive::None))) { TType::none() } else { TType::Never };
            }
            make_union(members.iter().filter(|m| !matches!(m, TType::Primitive(Primitive::None))).cloned().collect())
        }
        TType::Unknown => if keep_none { TType::none() } else { TType::Unknown },
        other => if keep_none { TType::Never } else { other.clone() },
    }
}

/// Return `true` if `src` is assignable to `dst` under strict TypeScript-like rules.
pub fn is_assignable(src: &TType, dst: &TType, env: &TypeEnv) -> bool
{
    let mut visited = VisitedSet::new();
    is_assignable_inner(src, dst, env, &mut visited)
}

/// Sound coinductive assignability check: `visited` tracks only the active recursion stack
/// and is ALWAYS popped on return so failed `Union` branches cannot poison sibling branches.
pub(crate) fn is_assignable_inner(raw_src: &TType, raw_dst: &TType, env: &TypeEnv, visited: &mut VisitedSet) -> bool
{
    let src = resolve_type(raw_src, env);
    let dst = resolve_type(raw_dst, env);
    if src == dst { return true; }

    let key = (format!("{src:?}"), format!("{dst:?}"));
    if !visited.insert(key.clone()) { return true; }
    let ok = is_assignable_body(&src, &dst, env, visited);
    visited.remove(&key);
    ok
}

fn is_assignable_body(src: &TType, dst: &TType, env: &TypeEnv, visited: &mut VisitedSet) -> bool
{
    if matches!(src, TType::Never | TType::Error) || matches!(dst, TType::Unknown | TType::Error) { return true; }
    if let TType::Union(members) = src { return members.iter().all(|m| is_assignable_inner(m, dst, env, visited)); }
    if let TType::Class(sc) = src
    {
        if let Some(vars) = crate::types::_union_base::expand_union_base_classes(sc, env)
        {
            return vars.iter().all(|v| is_assignable_inner(&TType::Class(v.clone()), dst, env, visited));
        }
    }
    if let TType::Union(members) = dst { return members.iter().any(|m| is_assignable_inner(src, m, env, visited)); }
    if matches!(src, TType::Unknown) { return false; }

    match (src, dst)
    {
        (TType::TypeRef(a), TType::TypeRef(b)) => a == b,
        (TType::GenericRef(a), TType::GenericRef(b)) =>
        {
            a.0 == b.0 && a.1.len() == b.1.len()
                && a.1.iter().zip(b.1.iter()).all(|(x, y)| invariant_equal(x, y, env, visited))
        }
        (TType::TypeVar { name: sn, bound: sb }, TType::TypeVar { name: dn, bound: db }) =>
        {
            if sn == dn { return sb == db; }
            sb.as_ref().is_some_and(|b| is_assignable_inner(b, dst, env, visited))
        }
        (TType::TypeVar { bound: Some(b), .. }, _) => is_assignable_inner(b, dst, env, visited),
        (TType::Literal(sv), TType::Literal(dv)) => sv == dv,
        (TType::Literal(sv), _) => is_assignable_inner(&literal_primitive(sv), dst, env, visited),
        (TType::TypeGuard(_) | TType::TypeIs(_), TType::Primitive(Primitive::Bool)) => true,
        (TType::TypeGuard(a), TType::TypeGuard(b)) | (TType::TypeIs(a), TType::TypeIs(b)) => is_assignable_inner(a, b, env, visited),
        (TType::Primitive(sp), TType::Primitive(dp)) => sp == dp
            || (*sp == Primitive::Int && matches!(*dp, Primitive::Float | Primitive::Complex))
            || (*sp == Primitive::Float && *dp == Primitive::Complex),
        (TType::List(se), TType::List(de)) | (TType::Set(se), TType::Set(de)) => mutable_container_assignable(se, de, env, visited),
        (TType::Dict(sk, sv), TType::Dict(dk, dv)) =>
        {
            let (rsk, rsv) = (resolve_type(sk, env), resolve_type(sv, env));
            if matches!(rsk, TType::Never) && matches!(rsv, TType::Never) { return true; }
            invariant_equal(&rsk, dk, env, visited) && invariant_equal(&rsv, dv, env, visited)
        }
        (TType::Tuple { elems: se, variadic: sv }, TType::Tuple { elems: de, variadic: dv }) => tuple_assignable(se, *sv, de, *dv, env, visited),
        (TType::TypedDict(ss), TType::TypedDict(ds)) => fields_assignable(&ss.fields, &ds.fields, ss.name.is_none(), env, visited),
        (TType::Func(sf), TType::Func(df)) => func_assignable(sf, df, env, visited),
        (TType::Class(_) | TType::Interface(_), TType::Func(df)) =>
            callable_sig(src, env).is_some_and(|cm| func_assignable(&cm, df, env, visited)),
        (TType::Class(_) | TType::Interface(_), TType::Interface(di)) => interface_assignable(src, di, env, visited),
        (TType::Class(sc), TType::Class(dc)) => is_subclass(sc, dc, env, &mut BTreeSet::new(), visited),
        (TType::Class(sc), dst_p @ TType::Primitive(_)) =>
            sc.base_types.iter().any(|bt| is_assignable_inner(bt, dst_p, env, visited)),
        (TType::Super(a), TType::Super(b)) => a == b,
        _ => collection_assignable(src, dst, env, visited),
    }
}

fn invariant_equal(a: &TType, b: &TType, env: &TypeEnv, visited: &mut VisitedSet) -> bool
{
    is_assignable_inner(a, b, env, visited) && is_assignable_inner(b, a, env, visited)
}

fn mutable_container_assignable(src_elem: &TType, dst_elem: &TType, env: &TypeEnv, visited: &mut VisitedSet) -> bool
{
    let resolved = resolve_type(src_elem, env);
    if matches!(resolved, TType::Never) { return true; }
    invariant_equal(&resolved, dst_elem, env, visited)
}
