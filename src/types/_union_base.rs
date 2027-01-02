//! Helpers for runtime class unions produced by `if`/`else` conditional class definitions (`#271`).

use std::collections::BTreeSet;

use crate::types::mro::MemberBundle;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FieldSpec, FuncType, PropertySpec, TType};

const MAX_BASE_COMBOS: usize = 16;

/// Return `true` if `ty` resolves to a non-empty union whose every member resolves to a `Class`.
pub fn is_class_union(ty: &TType, env: &TypeEnv) -> bool
{
    let TType::Union(ms) = resolve_type(ty, env) else { return false; };
    !ms.is_empty() && ms.iter().all(|m| matches!(resolve_type(m, env), TType::Class(_)))
}

fn expand_rec(cls: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> Option<Vec<ClassType>>
{
    if !seen.insert(cls.def_id.clone()) { return None; }
    let use_base_types = !cls.base_types.is_empty();
    let raw_bases: Vec<TType> = if use_base_types { cls.base_types.clone() }
    else { cls.bases.iter().map(|b| TType::TypeRef(b.clone())).collect() };
    let mut expanded_any = false;
    let mut slots: Vec<Vec<TType>> = Vec::with_capacity(raw_bases.len());
    for bt in raw_bases
    {
        let r = resolve_type(&bt, env);
        if let TType::Union(ms) = &r
        {
            if !ms.is_empty() && ms.iter().all(|m| matches!(resolve_type(m, env), TType::Class(_)))
            {
                expanded_any = true;
                slots.push(ms.iter().map(|m| resolve_type(m, env)).collect());
                continue;
            }
        }
        if let TType::Class(bc) = &r
        {
            if let Some(bvars) = expand_rec(bc, env, seen)
            {
                expanded_any = true;
                slots.push(bvars.into_iter().map(TType::Class).collect());
                continue;
            }
        }
        slots.push(vec![bt]);
    }
    seen.remove(&cls.def_id);
    if !expanded_any { return None; }
    let mut combos: Vec<Vec<TType>> = vec![Vec::new()];
    for slot in slots
    {
        let mut next = Vec::new();
        for prefix in &combos
        {
            for item in &slot
            {
                if next.len() >= MAX_BASE_COMBOS { break; }
                let mut row = prefix.clone();
                row.push(item.clone());
                next.push(row);
            }
        }
        combos = next;
    }
    Some(combos.into_iter().map(|bts| { let mut c = cls.clone(); c.base_types = bts; c }).collect())
}

/// Expand a class whose base (or ancestor) is a union of classes into concrete class variants.
pub fn expand_union_base_classes(cls: &ClassType, env: &TypeEnv) -> Option<Vec<ClassType>>
{
    expand_rec(cls, env, &mut BTreeSet::new())
}

/// Intersect member bundles across all concrete branches of a class union.
pub fn intersect_member_bundles(bundles: Vec<MemberBundle>) -> MemberBundle
{
    let Some((first, rest)) = bundles.split_first() else { return MemberBundle::default(); };
    let mut out = MemberBundle::default();
    for (name, f0) in &first.attrs
    {
        if !rest.iter().all(|b| b.attrs.contains_key(name)) { continue; }
        let tys: Vec<TType> = bundles.iter().map(|b| b.attrs[name].ty.clone()).collect();
        out.attrs.insert(name.clone(), FieldSpec
        {
            name: f0.name.clone(), ty: make_union(tys),
            required: bundles.iter().all(|b| b.attrs[name].required),
            is_private: bundles.iter().any(|b| b.attrs[name].is_private),
            has_default: bundles.iter().all(|b| b.attrs[name].has_default),
            dc_init: f0.dc_init, dc_kw_only: f0.dc_kw_only, dc_compare: f0.dc_compare, dc_init_only: f0.dc_init_only,
            is_class_var: bundles.iter().any(|b| b.attrs[name].is_class_var),
        });
    }
    for (name, p0) in &first.properties
    {
        if !rest.iter().all(|b| b.properties.contains_key(name)) { continue; }
        let tys: Vec<TType> = bundles.iter().map(|b| b.properties[name].ty.clone()).collect();
        let has_setter = bundles.iter().all(|b| b.properties[name].has_setter);
        let setter_ty = if has_setter
        {
            let sts: Option<Vec<TType>> = bundles.iter().map(|b| b.properties[name].setter_ty.clone()).collect();
            sts.map(make_union)
        }
        else { None };
        out.properties.insert(name.clone(), PropertySpec
        {
            name: p0.name.clone(), ty: make_union(tys), has_setter, setter_ty,
            is_private: bundles.iter().any(|b| b.properties[name].is_private),
        });
    }
    for (name, m0) in &first.methods
    {
        let (s0, c0, p0) = (first.static_methods.contains(name), first.class_methods.contains(name), first.private_methods.contains(name));
        let ok = rest.iter().all(|b|
        {
            b.methods.get(name).is_some_and(|m| m.params.len() == m0.params.len()
                && m.params.iter().zip(&m0.params).all(|(x, y)| x.kind == y.kind && x.name == y.name)
                && b.static_methods.contains(name) == s0 && b.class_methods.contains(name) == c0 && b.private_methods.contains(name) == p0)
        });
        if !ok { continue; }
        let params = m0.params.iter().enumerate().map(|(i, p0)|
        {
            let same_ty = rest.iter().all(|b| b.methods[name].params[i].ty == p0.ty);
            let all_def = bundles.iter().all(|b| b.methods[name].params[i].has_default);
            let ty = if same_ty { p0.ty.clone() } else { TType::Never };
            crate::types::typesys::ParamType::with_kind(p0.name.clone(), ty, all_def, p0.kind)
        }).collect();
        let rets: Vec<TType> = bundles.iter().map(|b| (*b.methods[name].ret).clone()).collect();
        out.methods.insert(name.clone(), FuncType
        {
            params, ret: Box::new(make_union(rets)), type_params: m0.type_params.clone(),
            is_async: m0.is_async, any_params: m0.any_params, is_lru_wrapped: m0.is_lru_wrapped, orderable_tps: m0.orderable_tps.clone(),
            overloads: Vec::new(), param_spec: m0.param_spec.clone(), tp_bounds: m0.tp_bounds.clone(),
        });
        if s0 { out.static_methods.insert(name.clone()); }
        if c0 { out.class_methods.insert(name.clone()); }
        if p0 { out.private_methods.insert(name.clone()); }
    }
    out
}

/// Return abstract method names left unimplemented on `cls` (unioning across union-base variants).
pub fn unimplemented_abstract_methods(cls: &ClassType, env: &TypeEnv) -> BTreeSet<String>
{
    if let Some(vars) = expand_union_base_classes(cls, env)
    {
        let mut out = BTreeSet::new();
        for v in &vars { out.extend(unimplemented_abstract_methods(v, env)); }
        return out;
    }
    let mut unimpl = BTreeSet::new();
    for node in crate::types::mro::c3_mro_nodes(&TType::Class(cls.clone()), env, true).into_iter().rev()
    {
        let TType::Class(c) = node else { continue; };
        for (mn, _) in &c.methods { if !c.abstract_methods.contains(mn) { unimpl.remove(mn); } }
        for p in &c.properties { if !c.abstract_methods.contains(&p.name) { unimpl.remove(&p.name); } }
        for a in &c.attrs { if !c.is_dataclass || a.has_default { unimpl.remove(&a.name); } }
        for am in &c.abstract_methods { unimpl.insert(am.clone()); }
    }
    unimpl
}
