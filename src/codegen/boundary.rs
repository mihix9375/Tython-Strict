//! Runtime `@boundary` guard emission and `TType`-to-spec serialization.

use std::collections::BTreeSet;

use crate::analysis::type_resolve::resolve_type_node;
use crate::codegen::_py_repr::{prim_name, py_repr_literal, py_repr_str};
use crate::codegen::runtime::RUNTIME_HELPER_NAME;
use crate::syntax::ast::{Expr, ExprKind, ParamNode};
use crate::types::subtyping::TypeEnv;
use crate::types::TType;

pub use crate::codegen::_spec_wrap::wrap_spec;

/// Return `true` if decorator AST expression represents `@boundary` or `@boundary(...)`.
pub fn is_boundary_decorator(dec: &Expr) -> bool
{
    match &dec.kind
    {
        ExprKind::Name(id) => id == "boundary",
        ExprKind::Call { func, .. } => matches!(&func.kind, ExprKind::Name(id) if id == "boundary"),
        _ => false,
    }
}

/// Return `(has_boundary, remaining_decorators)` with `@boundary` stripped.
pub fn strip_boundary_decorators(decorators: &[Expr]) -> (bool, Vec<&Expr>)
{
    let mut kept = Vec::new();
    let mut found = false;
    for dec in decorators
    {
        if is_boundary_decorator(dec) { found = true; }
        else { kept.push(dec); }
    }
    (found, kept)
}

/// Convert a `TType` into a Python runtime spec expression for `_tython_check`.
pub fn ttype_to_spec(t: &TType, type_env: &TypeEnv, seen: &BTreeSet<String>) -> String
{
    match t
    {
        TType::Primitive(p) => prim_name(*p).to_string(),
        TType::Unknown
        | TType::Never
        | TType::TypeVar { .. }
        | TType::Func(_)
        | TType::Interface(_)
        | TType::Class(_)
        | TType::Module(_) => "object".to_string(),
        TType::Literal(v) => format!("('literal', {})", py_repr_literal(v)),
        TType::List(elem) => format!("('list', {})", ttype_to_spec(elem, type_env, seen)),
        TType::Set(elem) => format!("('set', {})", ttype_to_spec(elem, type_env, seen)),
        TType::Dict(k, v) =>
        {
            format!("('dict', {}, {})", ttype_to_spec(k, type_env, seen), ttype_to_spec(v, type_env, seen))
        }
        TType::Tuple { elems, variadic } =>
        {
            if *variadic
            {
                let e = elems.first().map(|x| ttype_to_spec(x, type_env, seen)).unwrap_or_else(|| "object".into());
                return format!("tuple[{e}, ...]");
            }
            if elems.is_empty() { return "tuple[()]".to_string(); }
            let inner: Vec<String> = elems.iter().map(|e| ttype_to_spec(e, type_env, seen)).collect();
            format!("tuple[{}]", inner.join(", "))
        }
        TType::Union(members) =>
        {
            if !members.is_empty() && members.iter().all(|m| matches!(m, TType::Literal(_)))
            {
                let vals: Vec<String> = members.iter()
                    .filter_map(|m| if let TType::Literal(v) = m { Some(py_repr_literal(v)) } else { None })
                    .collect();
                return format!("('literal', {})", vals.join(", "));
            }
            let parts: Vec<String> = members.iter().map(|m| ttype_to_spec(m, type_env, seen)).collect();
            format!("('union', {})", parts.join(", "))
        }
        TType::TypedDict(shape) =>
        {
            let mut next_seen = seen.clone();
            if let Some(name) = &shape.name
            {
                if seen.contains(name) { return "object".to_string(); }
                next_seen.insert(name.clone());
            }
            let entries: Vec<String> = shape.fields.iter().map(|f|
            {
                let req = if f.required { "True" } else { "False" };
                format!("{}: ({}, {req})", py_repr_str(&f.name), ttype_to_spec(&f.ty, type_env, &next_seen))
            }).collect();
            format!("('shape', {{{}}})", entries.join(", "))
        }
        TType::TypeRef(name) =>
        {
            if seen.contains(name) { return "object".to_string(); }
            let Some(target) = type_env.get(name) else { return "object".to_string(); };
            let mut next_seen = seen.clone();
            next_seen.insert(name.clone());
            ttype_to_spec(target, type_env, &next_seen)
        }
    }
}

/// Emit `_tython_check(...)` calls for every non-self, non-unknown typed parameter.
pub fn emit_boundary_checks(
    fn_name: &str,
    fn_type_params: &[String],
    params: &[ParamNode],
    type_env: &TypeEnv,
    indent: &str,
    class_tp: &[String],
) -> Vec<String>
{
    let mut tp: BTreeSet<String> = class_tp.iter().cloned().collect();
    tp.extend(fn_type_params.iter().cloned());
    let mut lines = Vec::new();
    for (idx, p) in params.iter().enumerate()
    {
        if idx == 0 && (p.name == "self" || p.name == "cls") { continue; }
        let Some(type_ann) = &p.type_ann else { continue; };
        let mut ignored = Vec::new();
        let resolved = resolve_type_node(type_ann, type_env, &mut ignored, "<emit>", &tp, None);
        if matches!(resolved, TType::Unknown) { continue; }
        let mut spec = ttype_to_spec(&resolved, type_env, &BTreeSet::new());
        let param_var = if let Some(rest) = p.name.strip_prefix("**")
        {
            spec = format!("('dict', str, {spec})");
            rest
        }
        else if let Some(rest) = p.name.strip_prefix('*')
        {
            spec = format!("tuple[{spec}, ...]");
            rest
        }
        else { p.name.as_str() };
        let label = py_repr_str(&format!("{fn_name}({param_var})"));
        let single = format!("{indent}{RUNTIME_HELPER_NAME}({param_var}, {spec}, {label})");
        if single.len() <= 100
        {
            lines.push(single);
        }
        else
        {
            let inner = format!("{indent}    ");
            lines.push(format!("{indent}{RUNTIME_HELPER_NAME}("));
            lines.push(format!("{inner}{param_var},"));
            lines.extend(wrap_spec(&spec, &inner, ","));
            lines.push(format!("{inner}{label},"));
            lines.push(format!("{indent})"));
        }
    }
    lines
}
