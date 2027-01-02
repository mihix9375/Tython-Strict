//! Single-source-of-truth Python C3 MRO linearization and inherited member lookup.

use std::collections::{BTreeSet, HashMap};

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, PropertySpec, TType};

/// Collected members across a class's C3 MRO (derived overrides base).
#[derive(Debug, Default)]
pub struct MemberBundle
{
    pub attrs: HashMap<String, FieldSpec>,
    pub methods: HashMap<String, FuncType>,
    pub properties: HashMap<String, PropertySpec>,
    pub static_methods: BTreeSet<String>,
    pub class_methods: BTreeSet<String>,
    pub private_methods: BTreeSet<String>,
}

fn direct_base_entries(cls: &ClassType, env: &TypeEnv) -> Vec<(String, String, Option<ClassType>)>
{
    let mut out = Vec::new();
    if !cls.base_types.is_empty()
    {
        for bt in &cls.base_types
        {
            if let TType::Class(bc) = resolve_type(bt, env)
            {
                if bc.name == "Generic" { continue; }
                let opt = (bc.name != "object").then(|| bc.clone());
                out.push((bc.def_id, bc.name, opt));
            }
            else if matches!(bt, TType::TypeRef(n) if n == "object") { out.push(("object".into(), "object".into(), None)); }
        }
        return out;
    }
    for bn in &cls.bases
    {
        if bn == "Generic" { continue; }
        if bn == "object" { out.push(("object".into(), "object".into(), None)); continue; }
        if let TType::Class(c) = resolve_type(&TType::TypeRef(bn.clone()), env) { out.push((c.def_id.clone(), c.name.clone(), Some(c))); }
    }
    out
}

fn c3_merge_keyed<T: Clone>(mut seqs: Vec<Vec<(String, T)>>) -> Option<Vec<(String, T)>>
{
    let mut res = Vec::new();
    loop
    {
        seqs.retain(|s| !s.is_empty());
        if seqs.is_empty() { return Some(res); }
        let cand = seqs.iter().find_map(|s|
        {
            let h = &s[0].0;
            if seqs.iter().any(|o| o.len() > 1 && o[1..].iter().any(|x| &x.0 == h)) { None } else { Some(s[0].clone()) }
        })?;
        for s in &mut seqs { if s.first().is_some_and(|x| x.0 == cand.0) { s.remove(0); } }
        res.push(cand);
    }
}

/// Validate C3 MRO linearization for `cls`, returning `Err(msg)` if inconsistent (`#168`, `#202`).
pub fn compute_c3_mro_names(cls: &ClassType, env: &TypeEnv) -> Result<Vec<String>, String>
{
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(cls, env) { for v in &vars { compute_c3_mro_names(v, env)?; } return compute_c3_mro_names(&vars[0], env); }
    let mut seen_direct = BTreeSet::new();
    for (bid, bname, _) in direct_base_entries(cls, env) { if !seen_direct.insert(bid) { return Err(format!("Duplicate base class '{bname}' in class '{}'", cls.name)); } }
    c3_lin_names(cls, env, &mut BTreeSet::new()).map(|v| v.into_iter().map(|(_, n)| n).collect())
}

fn c3_lin_names(cls: &ClassType, env: &TypeEnv, stack: &mut BTreeSet<String>) -> Result<Vec<(String, String)>, String>
{
    if !stack.insert(cls.def_id.clone()) { return Ok(vec![(cls.def_id.clone(), cls.name.clone()), ("object".into(), "object".into())]); }
    let entries = direct_base_entries(cls, env);
    if entries.is_empty() { stack.remove(&cls.def_id); return Ok(vec![(cls.def_id.clone(), cls.name.clone()), ("object".into(), "object".into())]); }
    let mut seqs: Vec<Vec<(String, String)>> = Vec::with_capacity(entries.len() + 1);
    for (_, _, bc_opt) in &entries
    {
        let lin = match bc_opt { Some(bc) => c3_lin_names(bc, env, stack)?, None => vec![("object".into(), "object".into())] };
        seqs.push(lin);
    }
    seqs.push(entries.into_iter().map(|(id, n, _)| (id, n)).collect());
    stack.remove(&cls.def_id);
    let mut out = vec![(cls.def_id.clone(), cls.name.clone())];
    let merged = c3_merge_keyed(seqs).ok_or_else(|| format!("Cannot create a consistent method resolution order (MRO) for class '{}'", cls.name))?;
    out.extend(merged);
    Ok(out)
}

fn node_key(ty: &TType) -> String
{
    match ty { TType::Class(c) => c.def_id.clone(), TType::Interface(i) => format!("iface:{}", i.name), _ => String::new() }
}

fn resolved_direct_bases(cls: &ClassType, env: &TypeEnv) -> Vec<TType>
{
    let raw: Vec<TType> = if !cls.base_types.is_empty() { cls.base_types.clone() }
    else { cls.bases.iter().map(|bn| TType::TypeRef(bn.clone())).collect() };
    raw.into_iter().filter_map(|bt|
    {
        let r = resolve_type(&bt, env);
        match &r { TType::Class(c) if c.name != "Generic" && c.name != "object" => Some(r), TType::Interface(_) => Some(r), _ => None }
    }).collect()
}

fn fallback_dfs(cls: &ClassType, env: &TypeEnv, seen: &mut BTreeSet<String>, out: &mut Vec<TType>)
{
    if !seen.insert(cls.def_id.clone()) { return; }
    out.push(TType::Class(cls.clone()));
    for bt in resolved_direct_bases(cls, env)
    {
        match bt { TType::Class(bc) => fallback_dfs(&bc, env, seen, out), TType::Interface(i) if seen.insert(format!("iface:{}", i.name)) => out.push(TType::Interface(i)), _ => {} }
    }
}

fn c3_lin_nodes(ty: &TType, env: &TypeEnv, stack: &mut BTreeSet<String>) -> Vec<TType>
{
    let res = resolve_type(ty, env);
    let (key, cls_opt) = match &res { TType::Class(c) => (c.def_id.clone(), Some(c)), TType::Interface(i) => (format!("iface:{}", i.name), None), _ => return Vec::new() };
    if !stack.insert(key.clone()) { return Vec::new(); }
    let Some(cls) = cls_opt else { stack.remove(&key); return vec![res]; };
    let bases = resolved_direct_bases(cls, env);
    if bases.is_empty() { stack.remove(&key); return vec![res]; }
    let mut seqs: Vec<Vec<(String, TType)>> = Vec::with_capacity(bases.len() + 1);
    let mut tail = Vec::with_capacity(bases.len());
    for bt in bases
    {
        seqs.push(c3_lin_nodes(&bt, env, stack).into_iter().map(|n| (node_key(&n), n)).collect());
        tail.push((node_key(&bt), bt));
    }
    seqs.push(tail);
    stack.remove(&key);
    if let Some(merged) = c3_merge_keyed(seqs) { let mut out = vec![res]; out.extend(merged.into_iter().map(|(_, n)| n)); return out; }
    let mut fb = Vec::new();
    fallback_dfs(cls, env, &mut BTreeSet::new(), &mut fb);
    fb
}

/// Return C3 MRO nodes in **derived-first** order (`[Derived, Base1, ..., BaseN]`).
pub fn c3_mro_nodes(ty: &TType, env: &TypeEnv, include_self: bool) -> Vec<TType>
{
    let mut nodes = c3_lin_nodes(ty, env, &mut BTreeSet::new());
    if !include_self && !nodes.is_empty() { nodes.remove(0); }
    nodes
}

/// Collect class/interface members across C3 MRO (derived overrides base).
pub fn collect_members_c3(ty: &TType, env: &TypeEnv, include_self: bool, include_ifaces: bool, include_private: bool) -> MemberBundle
{
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = &res { if crate::types::_union_base::is_class_union(&res, env) { return crate::types::_union_base::intersect_member_bundles(ms.iter().map(|m| collect_members_c3(m, env, include_self, include_ifaces, include_private)).collect()); } }
    if let TType::Class(c) = &res { if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, env) { return crate::types::_union_base::intersect_member_bundles(vars.into_iter().map(|v| collect_members_c3(&TType::Class(v), env, include_self, include_ifaces, include_private)).collect()); } }
    let mut b = MemberBundle::default();
    for node in c3_mro_nodes(ty, env, include_self).into_iter().rev()
    {
        match node
        {
            TType::Class(c) =>
            {
                for a in c.attrs { if !include_private && a.is_private { b.attrs.remove(&a.name); } else { b.attrs.insert(a.name.clone(), a); } }
                for p in c.properties { if !include_private && p.is_private { b.properties.remove(&p.name); } else { b.properties.insert(p.name.clone(), p); } }
                for (mn, mf) in c.methods
                {
                    if !include_private && c.private_methods.contains(&mn) { b.methods.remove(&mn); b.static_methods.remove(&mn); b.class_methods.remove(&mn); b.private_methods.remove(&mn); continue; }
                    if c.static_methods.contains(&mn) { b.static_methods.insert(mn.clone()); } else { b.static_methods.remove(&mn); }
                    if c.class_methods.contains(&mn) { b.class_methods.insert(mn.clone()); } else { b.class_methods.remove(&mn); }
                    if c.private_methods.contains(&mn) { b.private_methods.insert(mn.clone()); } else { b.private_methods.remove(&mn); }
                    b.methods.insert(mn, mf);
                }
            }
            TType::Interface(i) if include_ifaces => { for a in i.attrs { b.attrs.insert(a.name.clone(), a); } for (mn, mf) in i.methods { b.methods.insert(mn, mf); } }
            _ => {}
        }
    }
    b
}

/// Return `(owner_def_id, owner_display_name)` if closest definition of `member` in C3 MRO is private.
pub fn find_private_owner_c3(ty: &TType, member: &str, env: &TypeEnv, include_self: bool) -> Option<(String, String)>
{
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = &res { return ms.iter().find_map(|m| find_private_owner_c3(m, member, env, include_self)); }
    if let TType::Class(c) = &res { if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, env) { return vars.iter().find_map(|v| find_private_owner_c3(&TType::Class(v.clone()), member, env, include_self)); } }
    for node in c3_mro_nodes(&res, env, include_self)
    {
        if let TType::Class(c) = node
        {
            if let Some(a) = c.attrs.iter().find(|a| a.name == member) { return a.is_private.then_some((c.def_id, c.name)); }
            if let Some(p) = c.properties.iter().find(|p| p.name == member) { return p.is_private.then_some((c.def_id, c.name)); }
            if c.methods.iter().any(|(mn, _)| mn == member) { return c.private_methods.contains(member).then_some((c.def_id, c.name)); }
        }
    }
    None
}
