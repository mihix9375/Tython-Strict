//! C3 MRO linearization, class member bundles, and private member lookup (delegating to `crate::types::mro`).

use std::collections::HashMap;

pub(crate) use crate::types::mro::MemberBundle as ClassBundle;
use crate::types::mro::{c3_mro_nodes, collect_members_c3, find_private_owner_c3};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, TType};

/// Return MRO nodes in **base-most to derived** order (matching legacy bundle fold callers).
pub(crate) fn mro_order(ty: &TType, env: &TypeEnv, include_self: bool) -> Vec<TType>
{
    c3_mro_nodes(ty, env, include_self).into_iter().rev().collect()
}

pub(crate) fn collect_class_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(ty, env, true, true, true)
}

pub(crate) fn collect_concrete_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(ty, env, true, false, true)
}

pub(crate) fn collect_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(&TType::Class(cls.clone()), env, false, true, true)
}

pub(crate) fn collect_concrete_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(&TType::Class(cls.clone()), env, false, false, true)
}

/// Collect own and inherited attributes and methods of a `ClassType` or `InterfaceType`.
pub fn collect_class_members(ty: &TType, env: &TypeEnv) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let b = collect_class_bundle(ty, env);
    (b.attrs, b.methods)
}

/// Return the owning class name if `member` is private on `ty` or an ancestor, else `None`.
pub fn find_private_owner(ty: &TType, member: &str, env: &TypeEnv) -> Option<String>
{
    find_private_owner_c3(ty, member, env, true)
}

pub(crate) fn find_private_owner_in_bases(cls: &ClassType, member: &str, env: &TypeEnv) -> Option<String>
{
    find_private_owner_c3(&TType::Class(cls.clone()), member, env, false)
}
