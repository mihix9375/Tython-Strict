//! MRO linearization, class member bundles, and private member lookup.

use std::collections::{BTreeSet, HashMap};

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, PropertySpec, TType};

/// Full member bundle collected across a class's MRO.
#[derive(Debug, Default)]
pub(crate) struct ClassBundle
{
    pub attrs: HashMap<String, FieldSpec>,
    pub methods: HashMap<String, FuncType>,
    pub properties: HashMap<String, PropertySpec>,
    pub static_methods: BTreeSet<String>,
    pub class_methods: BTreeSet<String>,
    pub private_methods: BTreeSet<String>,
}

fn push_mro_post(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>, out: &mut Vec<TType>)
{
    let res = match ty { TType::TypeRef(_) => resolve_type(ty, env), _ => ty.clone() };
    match &res
    {
        TType::Class(c) =>
        {
            if !seen.insert(c.name.clone()) { return; }
            if !c.base_types.is_empty() { for bt in c.base_types.iter().rev() { push_mro_post(bt, env, seen, out); } }
            else { for bn in c.bases.iter().rev() { push_mro_post(&TType::TypeRef(bn.clone()), env, seen, out); } }
            out.push(res);
        }
        TType::Interface(i) => { if seen.insert(i.name.clone()) { out.push(res); } }
        _ => {}
    }
}

pub(crate) fn mro_order(ty: &TType, env: &TypeEnv, include_self: bool) -> Vec<TType>
{
    let (mut seen, mut order) = (BTreeSet::new(), Vec::new());
    push_mro_post(ty, env, &mut seen, &mut order);
    if !include_self && !order.is_empty() { order.pop(); }
    order
}

fn bundle_from_order(order: &[TType], include_ifaces: bool) -> ClassBundle
{
    let mut b = ClassBundle::default();
    for node in order
    {
        match node
        {
            TType::Class(c) =>
            {
                for a in &c.attrs { b.attrs.insert(a.name.clone(), a.clone()); }
                for p in &c.properties { b.properties.insert(p.name.clone(), p.clone()); }
                for (mn, mf) in &c.methods
                {
                    b.methods.insert(mn.clone(), mf.clone());
                    if c.static_methods.contains(mn) { b.static_methods.insert(mn.clone()); } else { b.static_methods.remove(mn); }
                    if c.class_methods.contains(mn) { b.class_methods.insert(mn.clone()); } else { b.class_methods.remove(mn); }
                    if c.private_methods.contains(mn) { b.private_methods.insert(mn.clone()); } else { b.private_methods.remove(mn); }
                }
            }
            TType::Interface(i) if include_ifaces =>
            {
                for a in &i.attrs { b.attrs.insert(a.name.clone(), a.clone()); }
                for (mn, mf) in &i.methods { b.methods.insert(mn.clone(), mf.clone()); }
            }
            _ => {}
        }
    }
    b
}

pub(crate) fn collect_class_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(ty, env, true), true) }
pub(crate) fn collect_concrete_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(ty, env, true), false) }
pub(crate) fn collect_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(&TType::Class(cls.clone()), env, false), true) }
pub(crate) fn collect_concrete_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(&TType::Class(cls.clone()), env, false), false) }

/// Collect own and inherited attributes and methods of a `ClassType` or `InterfaceType`.
pub fn collect_class_members(ty: &TType, env: &TypeEnv) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let b = collect_class_bundle(ty, env);
    (b.attrs, b.methods)
}

fn check_private_in_order(order: &[TType], member: &str) -> Option<String>
{
    for node in order.iter().rev()
    {
        if let TType::Class(c) = node
        {
            if let Some(a) = c.attrs.iter().find(|a| a.name == member) { return if a.is_private { Some(c.name.clone()) } else { None }; }
            if let Some(p) = c.properties.iter().find(|p| p.name == member) { return if p.is_private { Some(c.name.clone()) } else { None }; }
            if c.methods.iter().any(|(mn, _)| mn == member) { return if c.private_methods.contains(member) { Some(c.name.clone()) } else { None }; }
        }
    }
    None
}

/// Return the owning class name if `member` is private on `ty` or an ancestor, else `None`.
pub fn find_private_owner(ty: &TType, member: &str, env: &TypeEnv) -> Option<String> { check_private_in_order(&mro_order(ty, env, true), member) }

pub(crate) fn find_private_owner_in_bases(cls: &ClassType, member: &str, env: &TypeEnv) -> Option<String> { check_private_in_order(&mro_order(&TType::Class(cls.clone()), env, false), member) }
