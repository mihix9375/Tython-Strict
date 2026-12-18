//! Resolution of function, interface, and class declaration ASTs for the binder.

use std::collections::BTreeSet;

use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, InterfaceMethod, ParamNode, Stmt, StmtKind, TypeNode};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, ParamType, TType};

/// Resolve parameter AST nodes into `ParamType` entries.
pub fn resolve_params(
    params: &[ParamNode],
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    type_params: &BTreeSet<String>,
    self_type: Option<&TType>,
) -> Vec<ParamType>
{
    params.iter().enumerate().map(|(idx, p)|
    {
        let ty = if idx == 0 && self_type.is_some() && (p.name == "self" || p.name == "cls") && p.type_ann.is_none()
        {
            self_type.cloned().unwrap_or(TType::Unknown)
        }
        else if let Some(ann) = &p.type_ann
        {
            resolve_type_node(ann, type_env, diagnostics, filename, type_params, None)
        }
        else { TType::Unknown };
        ParamType { name: p.name.clone(), ty, has_default: p.default.is_some() }
    }).collect()
}

/// Resolve a `StmtKind::FuncDef` signature into a `FuncType`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_func_type(
    name: &str,
    fn_type_params: &[String],
    params: &[ParamNode],
    ret: Option<&TypeNode>,
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    self_type: Option<&TType>,
    extra_type_params: &BTreeSet<String>,
) -> FuncType
{
    let mut tp = extra_type_params.clone();
    tp.extend(fn_type_params.iter().cloned());
    let resolved_params = resolve_params(params, type_env, diagnostics, filename, &tp, self_type);
    let ret_t = if let Some(r) = ret
    {
        resolve_type_node(r, type_env, diagnostics, filename, &tp, None)
    }
    else if self_type.is_some() && name == "__init__"
    {
        TType::none()
    }
    else { TType::Unknown };
    FuncType { params: resolved_params, ret: Box::new(ret_t), type_params: fn_type_params.to_vec() }
}

/// Resolve a `StmtKind::InterfaceDef` into an `InterfaceType`.
pub fn resolve_interface(
    name: &str,
    type_params: &[String],
    fields: &[InterfaceField],
    methods: &[InterfaceMethod],
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
) -> InterfaceType
{
    let tp: BTreeSet<String> = type_params.iter().cloned().collect();
    let self_ref = TType::TypeRef(name.to_string());
    let attrs = fields.iter().map(|f|
    {
        let ty = resolve_type_node(&f.type_ann, type_env, diagnostics, filename, &tp, None);
        FieldSpec::new(f.name.clone(), ty, !f.optional, false)
    }).collect();
    let resolved_methods = methods.iter().map(|m|
    {
        let params = resolve_params(&m.params, type_env, diagnostics, filename, &tp, Some(&self_ref));
        let ret = m.ret.as_ref().map_or(TType::Unknown, |r|
        {
            resolve_type_node(r, type_env, diagnostics, filename, &tp, None)
        });
        (m.name.clone(), FuncType { params, ret: Box::new(ret), type_params: Vec::new() })
    }).collect();
    InterfaceType { name: name.to_string(), attrs, methods: resolved_methods, type_params: type_params.to_vec() }
}

/// Resolve a `StmtKind::ClassDef` into a `ClassType`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_class(
    name: &str,
    type_params: &[String],
    bases: &[Expr],
    fields: &[InterfaceField],
    methods: &[Stmt],
    type_env: &TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
) -> ClassType
{
    let tp: BTreeSet<String> = type_params.iter().cloned().collect();
    let self_ref = TType::TypeRef(name.to_string());
    let attrs = fields.iter().map(|f|
    {
        let ty = resolve_type_node(&f.type_ann, type_env, diagnostics, filename, &tp, None);
        FieldSpec::new(f.name.clone(), ty, !f.optional, f.is_private)
    }).collect();
    let mut resolved_methods = Vec::new();
    let mut private_methods = BTreeSet::new();
    for m in methods
    {
        if let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, is_private, .. } = &m.kind
        {
            let fn_t = resolve_func_type(mn, mtp, params, ret.as_ref(), type_env, diagnostics, filename, Some(&self_ref), &tp);
            if *is_private { private_methods.insert(mn.clone()); }
            resolved_methods.push((mn.clone(), fn_t));
        }
    }
    let base_names = bases.iter().filter_map(|b| match &b.kind
    {
        ExprKind::Name(id) => Some(id.clone()),
        _ => None,
    }).collect();
    ClassType
    {
        name: name.to_string(),
        attrs,
        methods: resolved_methods,
        bases: base_names,
        type_params: type_params.to_vec(),
        private_methods,
    }
}
