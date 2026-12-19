//! Python C3 linearization check for class inheritance (`#168`).

use std::collections::BTreeSet;

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, TType};

/// Validate C3 MRO linearization for `cls`, returning `Err(msg)` if inconsistent.
pub(crate) fn check_c3_mro(cls: &ClassType, env: &TypeEnv) -> Result<Vec<String>, String>
{
    let mut direct: Vec<ClassType> = Vec::new();
    let mut seen_direct: BTreeSet<String> = BTreeSet::new();
    let base_ts: Vec<TType> = if !cls.base_types.is_empty() { cls.base_types.clone() }
    else { cls.bases.iter().map(|n| resolve_type(&TType::TypeRef(n.clone()), env)).collect() };
    for bt in base_ts
    {
        let TType::Class(bc) = resolve_type(&bt, env) else { continue; };
        if matches!(bc.name.as_str(), "object" | "Generic") { continue; }
        if !seen_direct.insert(bc.name.clone())
        {
            return Err(format!("Duplicate base class '{}' in class '{}'", bc.name, cls.name));
        }
        direct.push(bc);
    }
    if direct.is_empty() { return Ok(vec![cls.name.clone()]); }
    let mut seqs: Vec<Vec<String>> = Vec::with_capacity(direct.len() + 1);
    for bc in &direct { seqs.push(c3_lin(bc, env, &mut BTreeSet::new())?); }
    seqs.push(direct.iter().map(|b| b.name.clone()).collect());
    let mut out = vec![cls.name.clone()];
    out.extend(c3_merge(seqs).ok_or_else(|| format!("Cannot create a consistent method resolution order (MRO) for class '{}'", cls.name))?);
    Ok(out)
}

fn c3_lin(cls: &ClassType, env: &TypeEnv, stack: &mut BTreeSet<String>) -> Result<Vec<String>, String>
{
    if !stack.insert(cls.name.clone()) { return Ok(vec![cls.name.clone()]); }
    let base_ts: Vec<TType> = if !cls.base_types.is_empty() { cls.base_types.clone() }
    else { cls.bases.iter().map(|n| resolve_type(&TType::TypeRef(n.clone()), env)).collect() };
    let mut direct = Vec::new();
    for bt in base_ts
    {
        let TType::Class(bc) = resolve_type(&bt, env) else { continue; };
        if !matches!(bc.name.as_str(), "object" | "Generic") { direct.push(bc); }
    }
    if direct.is_empty() { stack.remove(&cls.name); return Ok(vec![cls.name.clone()]); }
    let mut seqs = Vec::with_capacity(direct.len() + 1);
    for bc in &direct { seqs.push(c3_lin(bc, env, stack)?); }
    seqs.push(direct.iter().map(|b| b.name.clone()).collect());
    stack.remove(&cls.name);
    let mut out = vec![cls.name.clone()];
    out.extend(c3_merge(seqs).ok_or_else(|| format!("Cannot create a consistent method resolution order (MRO) for class '{}'", cls.name))?);
    Ok(out)
}

fn c3_merge(mut seqs: Vec<Vec<String>>) -> Option<Vec<String>>
{
    let mut res = Vec::new();
    loop
    {
        seqs.retain(|s| !s.is_empty());
        if seqs.is_empty() { return Some(res); }
        let cand = seqs.iter().find_map(|s|
        {
            let h = &s[0];
            let in_tail = seqs.iter().any(|other| other.len() > 1 && other[1..].contains(h));
            if in_tail { None } else { Some(h.clone()) }
        })?;
        res.push(cand.clone());
        for s in &mut seqs { if s.first() == Some(&cand) { s.remove(0); } }
    }
}

/// Reject self-refs or not-yet-defined types inside generic base class type arguments (`#169`).
pub(super) fn check_base_type_arg_defined(
    cls_name: &str, tn: &crate::syntax::ast::TypeNode, tp_set: &BTreeSet<String>,
    span: crate::syntax::token::Span, ctx: &mut crate::analysis::check_ctx::CheckContext,
)
{
    use crate::syntax::ast::TypeNode;
    match tn
    {
        TypeNode::Named { name, args, span: ns, .. } =>
        {
            let skip = matches!(name.as_str(), "int" | "float" | "str" | "bool" | "bytes" | "None" | "range" | "unknown" | "object" | "never" | "Never" | "NoReturn" | "list" | "dict" | "set" | "tuple" | "type" | "Union" | "Optional" | "Callable" | "Iterable" | "Iterator" | "Sequence" | "Mapping" | "Awaitable" | "Literal" | "Final" | "Any" | "Self")
                || tp_set.contains(name) || crate::analysis::builtins::EXCEPTION_NAMES.contains(&name.as_str());
            if !skip
            {
                let root = name.split('.').next().unwrap_or(name);
                if name == cls_name { ctx.span_error(*ns, "TY202", format!("Class '{cls_name}' referenced before definition in base class type argument")); }
                else if ctx.scopes.lookup(ctx.scope, root).is_some() && !ctx.runtime_defined.contains(root) { ctx.span_error(*ns, "TY202", format!("Type '{name}' referenced before definition in base class type argument")); }
            }
            for a in args { check_base_type_arg_defined(cls_name, a, tp_set, span, ctx); }
        }
        TypeNode::Union { members, .. } => for m in members { check_base_type_arg_defined(cls_name, m, tp_set, span, ctx); },
        TypeNode::Callable { params, ret, .. } => { for p in params { check_base_type_arg_defined(cls_name, p, tp_set, span, ctx); } check_base_type_arg_defined(cls_name, ret, tp_set, span, ctx); }
        TypeNode::DictShape { fields, .. } => for f in fields { check_base_type_arg_defined(cls_name, &f.type_node, tp_set, span, ctx); },
        _ => {}
    }
}
