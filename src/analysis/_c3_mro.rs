//! Python C3 linearization check for class inheritance (`#168`).

use std::collections::BTreeSet;

use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, TType};

fn direct_base_entries(cls: &ClassType, env: &TypeEnv) -> Vec<(String, Option<ClassType>)>
{
    let mut out = Vec::new();
    if !cls.bases.is_empty()
    {
        for bn in &cls.bases
        {
            if bn == "Generic" { continue; }
            if bn == "object" { out.push(("object".to_string(), None)); continue; }
            let tail = bn.rsplit('.').next().unwrap_or(bn.as_str());
            let bc = cls.base_types.iter().find_map(|bt| match resolve_type(bt, env) { TType::Class(c) if c.name == *bn || c.name == tail => Some(c), _ => None })
                .or_else(|| match resolve_type(&TType::TypeRef(bn.clone()), env) { TType::Class(c) => Some(c), _ => None });
            if let Some(c) = bc { out.push((c.name.clone(), Some(c))); }
        }
        return out;
    }
    for bt in &cls.base_types
    {
        if let TType::Class(bc) = resolve_type(bt, env)
        {
            if bc.name == "Generic" { continue; }
            out.push((bc.name.clone(), (bc.name != "object").then_some(bc)));
        }
    }
    out
}

/// Validate C3 MRO linearization for `cls`, returning `Err(msg)` if inconsistent (`#168`, `#202`).
pub(crate) fn check_c3_mro(cls: &ClassType, env: &TypeEnv) -> Result<Vec<String>, String>
{
    let mut seen_direct: BTreeSet<String> = BTreeSet::new();
    let entries = direct_base_entries(cls, env);
    for (bn, _) in &entries
    {
        if !seen_direct.insert(bn.clone())
        {
            return Err(format!("Duplicate base class '{bn}' in class '{}'", cls.name));
        }
    }
    if entries.is_empty() { return Ok(vec![cls.name.clone(), "object".to_string()]); }
    let mut seqs: Vec<Vec<String>> = Vec::with_capacity(entries.len() + 1);
    for (_, bc_opt) in &entries
    {
        match bc_opt
        {
            Some(bc) => seqs.push(c3_lin(bc, env, &mut BTreeSet::new())?),
            None => seqs.push(vec!["object".to_string()]),
        }
    }
    seqs.push(entries.into_iter().map(|(bn, _)| bn).collect());
    let mut out = vec![cls.name.clone()];
    out.extend(c3_merge(seqs).ok_or_else(|| format!("Cannot create a consistent method resolution order (MRO) for class '{}'", cls.name))?);
    Ok(out)
}

fn c3_lin(cls: &ClassType, env: &TypeEnv, stack: &mut BTreeSet<String>) -> Result<Vec<String>, String>
{
    if !stack.insert(cls.name.clone()) { return Ok(vec![cls.name.clone(), "object".to_string()]); }
    let entries = direct_base_entries(cls, env);
    if entries.is_empty() { stack.remove(&cls.name); return Ok(vec![cls.name.clone(), "object".to_string()]); }
    let mut seqs = Vec::with_capacity(entries.len() + 1);
    for (_, bc_opt) in &entries
    {
        match bc_opt
        {
            Some(bc) => seqs.push(c3_lin(bc, env, stack)?),
            None => seqs.push(vec!["object".to_string()]),
        }
    }
    seqs.push(entries.into_iter().map(|(bn, _)| bn).collect());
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
