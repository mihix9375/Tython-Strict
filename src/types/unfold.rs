//! Recursive self-type unfolding and intra-module `TypeRef` / `GenericRef` materialization.

use std::collections::BTreeSet;

use crate::types::subst::apply_generic_args;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType,
    TypedDictShape,
};

/// Recursively replace `TypeRef(cls_name)` and `GenericRef(cls_name, args)` with `self_ty`
/// across containers, unions, tuples, callables, and `TypedDict` fields (without entering class bodies).
pub fn unfold_self_type(ty: &TType, self_ty: &TType, cls_name: &str) -> TType
{
    let go = |t: &TType| Box::new(unfold_self_type(t, self_ty, cls_name));
    match ty
    {
        TType::TypeRef(r) if r == cls_name => self_ty.clone(),
        TType::GenericRef(b) if b.0 == cls_name =>
        {
            let args: Vec<TType> = b.1.iter().map(|a| unfold_self_type(a, self_ty, cls_name)).collect();
            if matches!(self_ty, TType::Class(c) if !c.type_params.is_empty() && c.type_params.len() == args.len())
            {
                return apply_generic_args(self_ty, &args).unwrap_or_else(|| self_ty.clone());
            }
            TType::GenericRef(Box::new((b.0.clone(), args)))
        }
        TType::GenericRef(b) => TType::GenericRef(Box::new((
            b.0.clone(),
            b.1.iter().map(|a| unfold_self_type(a, self_ty, cls_name)).collect(),
        ))),
        TType::List(e) => TType::List(go(e)),
        TType::Set(e) => TType::Set(go(e)),
        TType::Sequence(e) => TType::Sequence(go(e)),
        TType::Iterable(e) => TType::Iterable(go(e)),
        TType::Iterator(e) => TType::Iterator(go(e)),
        TType::DictView(e) => TType::DictView(go(e)),
        TType::Awaitable(e) => TType::Awaitable(go(e)),
        TType::Type(e) => TType::Type(go(e)),
        TType::Dict(k, v) => TType::Dict(go(k), go(v)),
        TType::Mapping(kv) => TType::Mapping(Box::new((unfold_self_type(&kv.0, self_ty, cls_name), unfold_self_type(&kv.1, self_ty, cls_name)))),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| unfold_self_type(e, self_ty, cls_name)).collect(), variadic: *variadic },
        TType::Union(ms) => make_union(ms.iter().map(|m| unfold_self_type(m, self_ty, cls_name)).collect()),
        TType::TypedDict(s) => TType::TypedDict(TypedDictShape
        {
            name: s.name.clone(),
            fields: s.fields.iter().map(|f| map_field(f, |t| unfold_self_type(t, self_ty, cls_name))).collect(),
        }),
        TType::Func(f) => TType::Func(map_func(f, |t| unfold_self_type(t, self_ty, cls_name))),
        _ => ty.clone(),
    }
}

/// Materialize intra-module `TypeRef`/`GenericRef` nodes against the owning module's `type_env`,
/// preserving direct self-references inside `Class`/`Interface`/`TypedDict` definitions.
pub fn materialize_module_type(ty: &TType, env: &TypeEnv) -> TType
{
    let mut active = BTreeSet::new();
    materialize_rec(ty, env, &mut active)
}

fn materialize_rec(ty: &TType, env: &TypeEnv, active: &mut BTreeSet<String>) -> TType
{
    match ty
    {
        TType::TypeRef(r) if r != "object" =>
        {
            if active.contains(r) { return ty.clone(); }
            if let Some(target) = env.get(r)
            {
                active.insert(r.clone());
                let out = materialize_rec(target, env, active);
                active.remove(r);
                return out;
            }
            ty.clone()
        }
        TType::GenericRef(b) =>
        {
            let args: Vec<TType> = b.1.iter().map(|a| materialize_rec(a, env, active)).collect();
            if !active.contains(&b.0)
            {
                if let Some(target) = env.get(&b.0)
                {
                    active.insert(b.0.clone());
                    let base = materialize_rec(target, env, active);
                    active.remove(&b.0);
                    return apply_generic_args(&base, &args).unwrap_or(base);
                }
            }
            TType::GenericRef(Box::new((b.0.clone(), args)))
        }
        TType::List(e) => TType::List(Box::new(materialize_rec(e, env, active))),
        TType::Set(e) => TType::Set(Box::new(materialize_rec(e, env, active))),
        TType::Sequence(e) => TType::Sequence(Box::new(materialize_rec(e, env, active))),
        TType::Iterable(e) => TType::Iterable(Box::new(materialize_rec(e, env, active))),
        TType::Iterator(e) => TType::Iterator(Box::new(materialize_rec(e, env, active))),
        TType::DictView(e) => TType::DictView(Box::new(materialize_rec(e, env, active))),
        TType::Awaitable(e) => TType::Awaitable(Box::new(materialize_rec(e, env, active))),
        TType::Type(e) => TType::Type(Box::new(materialize_rec(e, env, active))),
        TType::Dict(k, v) => TType::Dict(Box::new(materialize_rec(k, env, active)), Box::new(materialize_rec(v, env, active))),
        TType::Mapping(kv) => TType::Mapping(Box::new((materialize_rec(&kv.0, env, active), materialize_rec(&kv.1, env, active)))),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| materialize_rec(e, env, active)).collect(), variadic: *variadic },
        TType::Union(ms) => make_union(ms.iter().map(|m| materialize_rec(m, env, active)).collect()),
        TType::TypedDict(s) =>
        {
            let inserted = s.name.as_ref().is_some_and(|n| active.insert(n.clone()));
            let fields = s.fields.iter().map(|f| map_field(f, |t| materialize_rec(t, env, active))).collect();
            if inserted { if let Some(ref n) = s.name { active.remove(n); } }
            TType::TypedDict(TypedDictShape { name: s.name.clone(), fields })
        }
        TType::Func(f) => TType::Func(map_func(f, |t| materialize_rec(t, env, active))),
        TType::Interface(i) =>
        {
            let inserted = active.insert(i.name.clone());
            let out = InterfaceType
            {
                name: i.name.clone(),
                attrs: i.attrs.iter().map(|f| map_field(f, |t| materialize_rec(t, env, active))).collect(),
                methods: i.methods.iter().map(|(n, f)| (n.clone(), map_func(f, |t| materialize_rec(t, env, active)))).collect(),
                type_params: i.type_params.clone(),
            };
            if inserted { active.remove(&i.name); }
            TType::Interface(out)
        }
        TType::Class(c) =>
        {
            let inserted = active.insert(c.name.clone());
            let out = ClassType
            {
                name: c.name.clone(),
                attrs: c.attrs.iter().map(|f| map_field(f, |t| materialize_rec(t, env, active))).collect(),
                methods: c.methods.iter().map(|(n, f)| (n.clone(), map_func(f, |t| materialize_rec(t, env, active)))).collect(),
                bases: c.bases.clone(),
                base_types: c.base_types.iter().map(|bt| materialize_rec(bt, env, active)).collect(),
                type_params: c.type_params.clone(),
                type_args: c.type_args.iter().map(|a| materialize_rec(a, env, active)).collect(),
                private_methods: c.private_methods.clone(),
                properties: c.properties.iter().map(|p| PropertySpec
                {
                    name: p.name.clone(),
                    ty: materialize_rec(&p.ty, env, active),
                    has_setter: p.has_setter,
                    setter_ty: p.setter_ty.as_ref().map(|st| materialize_rec(st, env, active)),
                    is_private: p.is_private,
                }).collect(),
                static_methods: c.static_methods.clone(),
                class_methods: c.class_methods.clone(),
                is_frozen: c.is_frozen, is_dataclass: c.is_dataclass, is_ordered: c.is_ordered,
                match_args: c.match_args.clone(), unsafe_hash: c.unsafe_hash, dc_eq: c.dc_eq,
            };
            if inserted { active.remove(&c.name); }
            TType::Class(out)
        }
        _ => ty.clone(),
    }
}

fn map_field(f: &FieldSpec, mut m: impl FnMut(&TType) -> TType) -> FieldSpec
{
    FieldSpec
    {
        name: f.name.clone(), ty: m(&f.ty), required: f.required, is_private: f.is_private,
        has_default: f.has_default, dc_init: f.dc_init, dc_kw_only: f.dc_kw_only,
        dc_compare: f.dc_compare, dc_init_only: f.dc_init_only,
    }
}

fn map_func(f: &FuncType, mut m: impl FnMut(&TType) -> TType) -> FuncType
{
    let params = f.params.iter().map(|p| ParamType::with_kind(p.name.clone(), m(&p.ty), p.has_default, p.kind)).collect();
    FuncType
    {
        params, ret: Box::new(m(&f.ret)), type_params: f.type_params.clone(),
        is_async: f.is_async, any_params: f.any_params, is_lru_wrapped: f.is_lru_wrapped,
        orderable_tps: f.orderable_tps.clone(),
    }
}
