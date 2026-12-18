//! Composite, structural, and nominal subtyping helpers.

use std::collections::{BTreeSet, HashMap};

use crate::types::subtyping::{is_assignable_inner, resolve_type, TypeEnv, VisitedSet};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, TType};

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

/// Check structural field compatibility for `TypedDictShape` and `InterfaceType`.
pub fn fields_assignable(
    src_fields: &[FieldSpec],
    dst_fields: &[FieldSpec],
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    let src_map: HashMap<&str, &FieldSpec> =
        src_fields.iter().map(|f| (f.name.as_str(), f)).collect();
    for df in dst_fields
    {
        let Some(sf) = src_map.get(df.name.as_str()).copied()
        else
        {
            if df.required { return false; }
            continue;
        };
        if df.required && !sf.required { return false; }
        if !is_assignable_inner(&sf.ty, &df.ty, env, visited) { return false; }
    }
    true
}

fn strip_self(fn_t: &FuncType) -> FuncType
{
    if let Some(first) = fn_t.params.first()
    {
        if first.name == "self"
        {
            return FuncType
            {
                params: fn_t.params[1..].to_vec(),
                ret: fn_t.ret.clone(),
                type_params: fn_t.type_params.clone(),
            };
        }
    }
    fn_t.clone()
}

/// Check function assignability: param counts (with defaults), contravariance, covariance.
pub fn func_assignable(
    src: &FuncType,
    dst: &FuncType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    if !is_assignable_inner(&src.ret, &dst.ret, env, visited) { return false; }
    let src_req = src.params.iter().filter(|p| !p.has_default).count();
    let dst_req = dst.params.iter().filter(|p| !p.has_default).count();
    if src_req > dst_req || src.params.len() < dst.params.len() { return false; }
    src.params.iter().zip(dst.params.iter()).all(|(sp, dp)| is_assignable_inner(&dp.ty, &sp.ty, env, visited))
}

/// Collect public/inherited fields and methods from a `ClassType` or `InterfaceType`.
pub fn collect_public_members(
    ty: &TType,
    env: &TypeEnv,
    seen: &mut BTreeSet<String>,
) -> (Vec<FieldSpec>, HashMap<String, FuncType>)
{
    let mut attrs_map: HashMap<String, FieldSpec> = HashMap::new();
    let mut methods: HashMap<String, FuncType> = HashMap::new();
    match ty
    {
        TType::Class(c) =>
        {
            if seen.insert(c.name.clone())
            {
                for base_name in &c.bases
                {
                    let base = resolve_type(&TType::TypeRef(base_name.clone()), env);
                    let (ba, bm) = collect_public_members(&base, env, seen);
                    for f in ba { attrs_map.insert(f.name.clone(), f); }
                    for (mn, mf) in bm { methods.insert(mn, mf); }
                }
            }
            for f in &c.attrs
            {
                if f.is_private { attrs_map.remove(&f.name); }
                else { attrs_map.insert(f.name.clone(), f.clone()); }
            }
            for (mn, mf) in &c.methods
            {
                if c.private_methods.contains(mn) { methods.remove(mn); }
                else { methods.insert(mn.clone(), mf.clone()); }
            }
        }
        TType::Interface(i) =>
        {
            for f in &i.attrs { attrs_map.insert(f.name.clone(), f.clone()); }
            for (mn, mf) in &i.methods { methods.insert(mn.clone(), mf.clone()); }
        }
        _ => {}
    }
    (attrs_map.into_values().collect(), methods)
}

/// Check structural conformance of a `ClassType` or `InterfaceType` to an `InterfaceType`.
pub fn interface_assignable(
    src: &TType,
    dst: &InterfaceType,
    env: &TypeEnv,
    visited: &mut VisitedSet,
) -> bool
{
    let mut seen = BTreeSet::new();
    let (src_attrs, src_methods) = collect_public_members(src, env, &mut seen);
    if !fields_assignable(&src_attrs, &dst.attrs, env, visited) { return false; }
    for (m_name, dm_fn) in &dst.methods
    {
        let Some(sm_fn) = src_methods.get(m_name) else { return false; };
        let s_clean = strip_self(sm_fn);
        let d_clean = strip_self(dm_fn);
        if !func_assignable(&s_clean, &d_clean, env, visited) { return false; }
    }
    true
}

/// Check nominal subclass relationship via bases.
pub fn is_subclass(
    src: &ClassType,
    dst: &ClassType,
    env: &TypeEnv,
    seen: &mut BTreeSet<String>,
) -> bool
{
    if src == dst { return true; }
    if !seen.insert(src.name.clone()) { return false; }
    for base_name in &src.bases
    {
        if base_name == &dst.name { return true; }
        let base = resolve_type(&TType::TypeRef(base_name.clone()), env);
        if let TType::Class(bc) = base
        {
            if is_subclass(&bc, dst, env, seen) { return true; }
        }
    }
    false
}
