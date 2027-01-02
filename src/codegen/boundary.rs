//! Runtime `@boundary` guard emission and `TType`-to-spec serialization.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::type_resolve::resolve_type_node;
use crate::codegen::_boundary_lookup::{
    collect_qualified_hints, lookup_alias, resolve_class_runtime_name,
};
use crate::codegen::_boundary_rec::{
    check_seen_thunk, format_iface_spec, resolve_boundary_thunks,
};
use crate::codegen::_py_repr::{prim_name, py_repr_literal, py_repr_str};
use crate::codegen::runtime::RUNTIME_HELPER_NAME;
use crate::syntax::ast::{Expr, ExprKind, ParamKind, ParamNode};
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
        if is_boundary_decorator(dec) { found = true; } else { kept.push(dec); }
    }
    (found, kept)
}

/// Convert a `TType` into a Python runtime spec expression for `_tython_check`.
pub fn ttype_to_spec(t: &TType, type_env: &TypeEnv, seen: &BTreeSet<String>) -> String
{
    let (mut ignored, hints) = (BTreeSet::new(), BTreeMap::new());
    ttype_to_spec_rec(t, type_env, seen, &mut ignored, &hints)
}

/// Convert a `TType` into a Python runtime spec expression, tracking recursive alias thunks.
pub(super) fn ttype_to_spec_rec(
    t: &TType,
    type_env: &TypeEnv,
    seen: &BTreeSet<String>,
    thunks: &mut BTreeSet<String>,
    hints: &BTreeMap<String, String>,
) -> String
{
    match t
    {
        TType::Primitive(p) => prim_name(*p).to_string(), TType::TypeGuard(_) | TType::TypeIs(_) => "bool".to_string(),
        TType::Range => "range".to_string(),
        TType::Unknown | TType::Never | TType::Error | TType::TypeVar { .. } | TType::Func(_)
        | TType::Module(_) | TType::Iterable(_) | TType::Iterator(_)
        | TType::AsyncIterable(_) | TType::AsyncIterator(_) | TType::Generator(_) | TType::AsyncGenerator(_)
        | TType::DictView(_) | TType::Awaitable(_) | TType::Super(_)
        | TType::GenericRef(_) | TType::Sequence(_) | TType::Mapping(_) => "object".to_string(),
        TType::Type(inner) => format!("('type', {})", ttype_to_spec_rec(inner, type_env, seen, thunks, hints)),
        TType::Class(c) => resolve_class_runtime_name(c, type_env, hints),
        TType::Interface(iface) =>
        {
            if let Some(r) = check_seen_thunk(&iface.name, seen, type_env, thunks) { return r; }
            let mut next_seen = seen.clone();
            next_seen.insert(iface.name.clone());
            format_iface_spec(iface, type_env, &next_seen, thunks, hints)
        }
        TType::Literal(v) => format!("('literal', {})", py_repr_literal(v)),
        TType::List(e) => format!("('list', {})", ttype_to_spec_rec(e, type_env, seen, thunks, hints)),
        TType::Set(e) => format!("('set', {})", ttype_to_spec_rec(e, type_env, seen, thunks, hints)),
        TType::Dict(k, v) => format!(
            "('dict', {}, {})",
            ttype_to_spec_rec(k, type_env, seen, thunks, hints),
            ttype_to_spec_rec(v, type_env, seen, thunks, hints),
        ),
        TType::Tuple { elems, variadic } =>
        {
            if *variadic
            {
                let e = elems.first().map(|x| ttype_to_spec_rec(x, type_env, seen, thunks, hints))
                    .unwrap_or_else(|| "object".into());
                return format!("('tuple_var', {e})");
            }
            if elems.is_empty() { return "('tuple',)".to_string(); }
            let inner: Vec<String> = elems.iter()
                .map(|e| ttype_to_spec_rec(e, type_env, seen, thunks, hints)).collect();
            format!("('tuple', {})", inner.join(", "))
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
            let mut parts: Vec<String> = Vec::new();
            for m in members { let s = ttype_to_spec_rec(m, type_env, seen, thunks, hints); if !parts.contains(&s) { parts.push(s); } }
            if parts.len() == 1 { return parts.remove(0); }
            format!("('union', {})", parts.join(", "))
        }
        TType::TypedDict(shape) =>
        {
            let mut next_seen = seen.clone();
            if let Some(name) = &shape.name
            {
                if let Some(r) = check_seen_thunk(name, seen, type_env, thunks) { return r; }
                next_seen.insert(name.clone());
            }
            let entries: Vec<String> = shape.fields.iter().map(|f|
            {
                let req = if f.required { "True" } else { "False" };
                let fs = ttype_to_spec_rec(&f.ty, type_env, &next_seen, thunks, hints);
                format!("{}: ({fs}, {req})", py_repr_str(&f.name))
            }).collect();
            format!("('shape', {{{}}})", entries.join(", "))
        }
        TType::TypeRef(name) =>
        {
            if let Some(r) = check_seen_thunk(name, seen, type_env, thunks) { return r; }
            let Some(target) = lookup_alias(name, type_env) else { return "object".to_string(); };
            let mut next_seen = seen.clone();
            next_seen.insert(name.clone());
            ttype_to_spec_rec(target, type_env, &next_seen, thunks, hints)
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
    let mut ignored = BTreeMap::new();
    emit_boundary_checks_with_thunks(fn_name, fn_type_params, params, type_env, indent, class_tp, &mut ignored)
}

pub(super) fn emit_boundary_checks_with_thunks(
    fn_name: &str,
    fn_type_params: &[String],
    params: &[ParamNode],
    type_env: &TypeEnv,
    indent: &str,
    class_tp: &[String],
    thunks_out: &mut BTreeMap<String, String>,
) -> Vec<String>
{
    let mut tp: BTreeSet<String> = class_tp.iter().cloned().collect();
    tp.extend(fn_type_params.iter().cloned());
    let mut requested = BTreeSet::new();
    let mut lines = Vec::new();
    for (idx, p) in params.iter().enumerate()
    {
        if idx == 0 && (p.name == "self" || p.name == "cls") { continue; }
        let Some(type_ann) = &p.type_ann else { continue; };
        let mut ignored = Vec::new();
        let resolved = resolve_type_node(type_ann, type_env, &mut ignored, "<emit>", &tp, None);
        if matches!(crate::types::subtyping::resolve_type(&resolved, type_env), TType::Unknown) { continue; }
        let mut hints = BTreeMap::new();
        collect_qualified_hints(type_ann, type_env, &mut hints);
        let mut spec = ttype_to_spec_rec(&resolved, type_env, &BTreeSet::new(), &mut requested, &hints);
        match p.kind
        {
            ParamKind::KwArgs => spec = format!("('dict', str, {spec})"),
            ParamKind::VarArgs => spec = format!("('tuple_var', {spec})"),
            _ => {}
        }
        let param_var = p.name.as_str();
        let label = py_repr_str(&format!("{fn_name}({param_var})"));
        let single = format!("{indent}{RUNTIME_HELPER_NAME}({param_var}, {spec}, {label})");
        if single.len() <= 100 { lines.push(single); }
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
    resolve_boundary_thunks(&requested, type_env, thunks_out);
    lines
}
