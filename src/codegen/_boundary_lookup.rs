//! Module-qualified class lookup, alias lookup, and dotted TypeNode hints for `@boundary`.

use std::collections::BTreeMap;

use crate::syntax::ast::TypeNode;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, ModuleType, TType};

/// Look up an alias or type in `type_env` or imported `ModuleType` namespaces.
pub(super) fn lookup_alias<'a>(name: &str, type_env: &'a TypeEnv) -> Option<&'a TType>
{
    if let Some(t) = type_env.get(name) { return Some(t); }
    for val in type_env.values()
    {
        if let TType::Module(m) = val
        {
            if let Some(found) = lookup_in_module(m, name) { return Some(found); }
        }
    }
    None
}

fn lookup_in_module<'a>(m: &'a ModuleType, name: &str) -> Option<&'a TType>
{
    if let Some((_, t)) = m.types.iter().find(|(k, _)| k == name) { return Some(t); }
    for (_, sub) in m.members.iter().chain(m.types.iter())
    {
        if let TType::Module(sm) = sub
        {
            if let Some(found) = lookup_in_module(sm, name) { return Some(found); }
        }
    }
    None
}

fn classes_match(a: &ClassType, b: &ClassType) -> bool
{
    a.def_id == b.def_id
}

fn find_class_in_mod(m: &ModuleType, prefix: &str, target: &ClassType) -> Option<String>
{
    for (tname, ty) in &m.types
    {
        if crate::types::is_internal_type_key(tname) || m.private_names.contains(tname) { continue; }
        if let TType::Class(mc) = ty
        {
            if classes_match(mc, target) { return Some(format!("{prefix}.{tname}")); }
        }
    }
    for (sname, ty) in m.members.iter().chain(m.types.iter())
    {
        if let TType::Module(sm) = ty
        {
            if let Some(found) = find_class_in_mod(sm, &format!("{prefix}.{sname}"), target)
            {
                return Some(found);
            }
        }
    }
    None
}

/// Collect `(short_name -> qualified_name)` hints from dotted `TypeNode::Named` references.
pub(super) fn collect_qualified_hints(node: &TypeNode, type_env: &TypeEnv, out: &mut BTreeMap<String, String>)
{
    match node
    {
        TypeNode::Named { name, args, .. } =>
        {
            if let Some((head, _)) = name.split_once('.')
            {
                if matches!(type_env.get(head), Some(TType::Module(_)))
                {
                    if let Some(last) = name.rsplit('.').next() { out.insert(last.to_string(), name.clone()); }
                }
            }
            for a in args { collect_qualified_hints(a, type_env, out); }
        }
        TypeNode::Union { members, .. } => for m in members { collect_qualified_hints(m, type_env, out); },
        TypeNode::DictShape { fields, .. } => for f in fields { collect_qualified_hints(&f.type_node, type_env, out); },
        TypeNode::Callable { params, ret, .. } =>
        {
            for p in params { collect_qualified_hints(p, type_env, out); }
            collect_qualified_hints(ret, type_env, out);
        }
        TypeNode::Annotated { inner, .. } => collect_qualified_hints(inner, type_env, out),
        TypeNode::Literal { .. } | TypeNode::Ellipsis { .. } | TypeNode::EmptyTuple { .. } => {}
    }
}

/// Resolve the runtime Python class reference (`Cls`, alias, or `mod.Cls`) for `c`.
pub(super) fn resolve_class_runtime_name(
    c: &ClassType,
    type_env: &TypeEnv,
    hints: &BTreeMap<String, String>,
) -> String
{
    if let Some(TType::Class(local_c)) = type_env.get(&c.name)
    {
        if classes_match(local_c, c) { return c.name.clone(); }
    }
    for (k, v) in type_env
    {
        if crate::types::is_internal_type_key(k) { continue; }
        if let TType::Class(ac) = v { if classes_match(ac, c) { return k.clone(); } }
    }
    for (mod_key, v) in type_env
    {
        if let TType::Module(m) = v { if let Some(found) = find_class_in_mod(m, mod_key, c) { return found; } }
    }
    if let Some(q) = hints.get(&c.name) { return q.clone(); }
    c.name.clone()
}
