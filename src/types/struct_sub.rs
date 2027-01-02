//! Composite, structural, and nominal subtyping helpers (C3 MRO-backed).

use std::collections::{BTreeSet, HashMap};

pub use crate::types::_collection_sub::tuple_assignable;
pub use crate::types::_func_sub::func_assignable;
use crate::types::mro::{c3_mro_nodes, collect_members_c3};
use crate::types::subtyping::{is_assignable_inner, resolve_type, TypeEnv, VisitedSet};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, ParamKind, TType};

/// Check structural field compatibility for `TypedDictShape` and `InterfaceType`.
/// Mutable non-literal sources require invariant field types and explicit declaration of optional keys.
pub fn fields_assignable(
    src_fields: &[FieldSpec],
    dst_fields: &[FieldSpec],
    src_is_literal: bool,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    let src_map: HashMap<&str, &FieldSpec> = src_fields.iter().map(|f| (f.name.as_str(), f)).collect();
    for df in dst_fields
    {
        let Some(sf) = src_map.get(df.name.as_str()).copied() else
        {
            if !src_is_literal || df.required { return false; }
            continue;
        };
        if df.required && !sf.required { return false; }
        if !is_assignable_inner(&sf.ty, &df.ty, env, visited) { return false; }
        if !src_is_literal && !is_assignable_inner(&df.ty, &sf.ty, env, visited) { return false; }
    }
    true
}

/// Strip leading receiver parameter (`self` or `cls`) unless the method is `@staticmethod`.
pub fn strip_self_for(fn_t: &FuncType, is_static: bool) -> FuncType
{
    if !is_static
    {
        if let Some(first) = fn_t.params.first()
        {
            if matches!(first.name.as_str(), "self" | "cls")
                && matches!(first.kind, ParamKind::PosOnly | ParamKind::PosOrKw)
            {
                return FuncType
                {
                    params: fn_t.params[1..].to_vec(),
                    ret: fn_t.ret.clone(),
                    type_params: fn_t.type_params.clone(),
                    is_async: fn_t.is_async,
                    any_params: fn_t.any_params,
                    is_lru_wrapped: fn_t.is_lru_wrapped,
                    orderable_tps: fn_t.orderable_tps.clone(),
                    overloads: fn_t.overloads.iter().map(|o| strip_self_for(o, false)).collect(),
                    param_spec: fn_t.param_spec.clone(),
                    tp_bounds: fn_t.tp_bounds.clone(),
                };
            }
        }
    }
    fn_t.clone()
}

type MemberBundle = (HashMap<String, FieldSpec>, HashMap<String, FuncType>, BTreeSet<String>);

pub(crate) fn collect_public_members_full(ty: &TType, env: &TypeEnv, _seen: &mut BTreeSet<String>) -> MemberBundle
{
    let b = collect_members_c3(ty, env, true, true, false);
    let mut attrs = b.attrs;
    for (name, p) in b.properties
    {
        attrs.insert(name.clone(), FieldSpec::new(name, p.ty, true, false));
    }
    (attrs, b.methods, b.static_methods)
}

/// Collect public/inherited fields (including `@property`) and methods from a `ClassType` or `InterfaceType`.
pub fn collect_public_members(
    ty: &TType,
    env: &TypeEnv,
    seen: &mut BTreeSet<String>,
) -> (Vec<FieldSpec>, HashMap<String, FuncType>)
{
    let (attrs_map, methods, _) = collect_public_members_full(ty, env, seen);
    (attrs_map.into_values().collect(), methods)
}

fn field_unwritable(ty: &TType, df: &FieldSpec, env: &TypeEnv, visited: &mut VisitedSet) -> Option<bool>
{
    let mro = c3_mro_nodes(ty, env, true);
    let any_frozen = mro.iter().any(|n| matches!(n, TType::Class(c) if c.is_frozen));
    for node in mro
    {
        let TType::Class(c) = node else { continue; };
        if let Some(p) = c.properties.iter().find(|p| !p.is_private && p.name == df.name)
        {
            return Some(!p.has_setter || !is_assignable_inner(&df.ty, p.setter_ty.as_ref().unwrap_or(&p.ty), env, visited));
        }
        if c.attrs.iter().any(|f| !f.is_private && f.name == df.name) { return Some(any_frozen); }
    }
    None
}

/// Check structural conformance of a `ClassType` or `InterfaceType` to an `InterfaceType`.
pub fn interface_assignable(
    src: &TType,
    dst: &InterfaceType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    let (src_attrs_map, src_methods, src_statics) = collect_public_members_full(src, env, &mut BTreeSet::new());
    let src_attrs: Vec<FieldSpec> = src_attrs_map.into_values().collect();
    if !fields_assignable(&src_attrs, &dst.attrs, false, env, visited) { return false; }
    if dst.attrs.iter().any(|df| field_unwritable(src, df, env, visited) == Some(true)) { return false; }
    for (m_name, dm_fn) in &dst.methods
    {
        let Some(sm_fn) = src_methods.get(m_name) else { return false; };
        let s_clean = strip_self_for(sm_fn, src_statics.contains(m_name));
        let d_clean = strip_self_for(dm_fn, false);
        if !func_assignable(&s_clean, &d_clean, env, visited) { return false; }
    }
    true
}

/// Check nominal subclass relationship across C3 MRO (including fallback `bases`).
pub fn is_subclass(src: &ClassType, dst: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>, visited: &mut VisitedSet) -> bool
{
    if src == dst { return true; }
    if src.def_id == dst.def_id && src.type_args.len() == dst.type_args.len()
    {
        if src.type_args.is_empty() { return true; }
        return src.type_args.iter().zip(&dst.type_args).all(|(s, d)| is_assignable_inner(s, d, env, visited) && is_assignable_inner(d, s, env, visited));
    }
    if !seen.insert(src.def_id.clone()) { return false; }
    let src_t = TType::Class(src.clone());
    for node in c3_mro_nodes(&src_t, env, false)
    {
        if let TType::Class(bc) = node
        {
            if bc.def_id == dst.def_id
            {
                if dst.type_args.is_empty() { return true; }
                if bc.type_args.len() == dst.type_args.len()
                    && bc.type_args.iter().zip(&dst.type_args).all(|(s, d)| is_assignable_inner(s, d, env, visited) && is_assignable_inner(d, s, env, visited))
                {
                    return true;
                }
            }
        }
    }
    if src.base_types.is_empty()
    {
        for base_name in &src.bases
        {
            if base_name == &dst.def_id || format!("builtin::{base_name}") == dst.def_id { return dst.type_args.is_empty(); }
            if let TType::Class(bc) = resolve_type(&TType::TypeRef(base_name.clone()), env)
            {
                if is_subclass(&bc, dst, env, seen, visited) { return true; }
            }
        }
    }
    false
}
