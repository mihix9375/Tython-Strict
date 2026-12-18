//! Function, class, Protocol, and TypedDict extraction for `.pyi` stubs.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_pyi_types::{
    expr_chain, resolve_pyi_type_node, strip_typing_prefix, type_node_base_name,
};
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, ParamNode, Stmt, StmtKind, SubscriptSlice, TypeNode};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    ClassType, FieldSpec, FuncType, InterfaceType, ParamType, TType, TypedDictShape,
};

pub(super) fn resolve_pyi_func(
    name: &str,
    type_params: &[String],
    params: &[ParamNode],
    ret: Option<&TypeNode>,
    type_env: &TypeEnv,
    known_tv: &BTreeSet<String>,
    self_type: Option<&TType>,
) -> FuncType
{
    let mut tp = known_tv.clone();
    tp.extend(type_params.iter().cloned());
    let mut resolved_params = Vec::with_capacity(params.len());
    for (idx, p) in params.iter().enumerate()
    {
        let pt = if idx == 0 && self_type.is_some() && (p.name == "self" || p.name == "cls") && p.type_ann.is_none()
        {
            self_type.cloned().unwrap_or(TType::Unknown)
        }
        else if let Some(ann) = &p.type_ann
        {
            resolve_pyi_type_node(ann, type_env, &tp, self_type)
        }
        else { TType::Unknown };
        resolved_params.push(ParamType { name: p.name.clone(), ty: pt, has_default: p.default.is_some() });
    }
    let ret_t = if let Some(r) = ret { resolve_pyi_type_node(r, type_env, &tp, self_type) }
    else if self_type.is_some() && name == "__init__" { TType::none() }
    else { TType::Unknown };
    FuncType { params: resolved_params, ret: Box::new(ret_t), type_params: type_params.to_vec() }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_pyi_class(
    name: &str,
    type_params: &[String],
    bases: &[Expr],
    fields: &[InterfaceField],
    methods: &[Stmt],
    body: &[Stmt],
    type_env: &TypeEnv,
    known_tv: &BTreeSet<String>,
) -> (TType, SymbolKind)
{
    let base_names: Vec<String> = bases.iter().map(base_expr_head).collect();
    let gen_tp = extract_generic_params(bases);
    let eff_tp = if !type_params.is_empty() { type_params.to_vec() } else { gen_tp };
    let mut tp_set = known_tv.clone();
    tp_set.extend(eff_tp.iter().cloned());
    let self_ref = TType::TypeRef(name.to_string());

    if base_names.iter().any(|b| b == "TypedDict")
    {
        let td_fields = extract_fields(fields, body, type_env, &tp_set, &self_ref, true);
        return (TType::TypedDict(TypedDictShape { name: Some(name.to_string()), fields: td_fields }), SymbolKind::TypeAlias);
    }
    let attrs = extract_fields(fields, body, type_env, &tp_set, &self_ref, false);
    let mut resolved_methods = Vec::new();
    for m in methods
    {
        if let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, .. } = &m.kind
        {
            let fn_t = resolve_pyi_func(mn, mtp, params, ret.as_ref(), type_env, &tp_set, Some(&self_ref));
            resolved_methods.push((mn.clone(), fn_t));
        }
    }
    if base_names.iter().any(|b| b == "Protocol")
    {
        return (
            TType::Interface(InterfaceType { name: name.to_string(), attrs, methods: resolved_methods, type_params: eff_tp }),
            SymbolKind::Interface,
        );
    }
    let kept: Vec<String> = base_names.into_iter().filter(|b| !b.is_empty() && b != "object" && b != "Generic").collect();
    (
        TType::Class(ClassType
        {
            name: name.to_string(), attrs, methods: resolved_methods,
            bases: kept, type_params: eff_tp, private_methods: BTreeSet::new(),
        }),
        SymbolKind::Class,
    )
}

fn base_expr_head(expr: &Expr) -> String
{
    let head = match &expr.kind
    {
        ExprKind::Subscript { value, .. } => expr_chain(value).unwrap_or_default(),
        _ => expr_chain(expr).unwrap_or_default(),
    };
    strip_typing_prefix(&head).to_string()
}

fn extract_generic_params(bases: &[Expr]) -> Vec<String>
{
    let mut out = Vec::new();
    for b in bases
    {
        let ExprKind::Subscript { value, slice } = &b.kind else { continue; };
        if strip_typing_prefix(&expr_chain(value).unwrap_or_default()) != "Generic" { continue; }
        if let SubscriptSlice::Index(idx) = slice.as_ref()
        {
            match &idx.kind
            {
                ExprKind::Name(n) => out.push(n.clone()),
                ExprKind::Tuple(vs) => for v in vs { if let ExprKind::Name(n) = &v.kind { out.push(n.clone()); } },
                _ => {}
            }
        }
    }
    out
}

fn extract_fields(
    fields: &[InterfaceField],
    body: &[Stmt],
    type_env: &TypeEnv,
    tp_set: &BTreeSet<String>,
    self_ref: &TType,
    is_typed_dict: bool,
) -> Vec<FieldSpec>
{
    let mut has_default_val: HashMap<&str, bool> = HashMap::new();
    for stmt in body
    {
        if let StmtKind::VarDecl { name, value, .. } = &stmt.kind
        {
            has_default_val.insert(name.as_str(), value.is_some());
        }
    }
    fields.iter().map(|f|
    {
        let base = type_node_base_name(&f.type_ann);
        let req = if is_typed_dict { !f.optional && base != "NotRequired" }
        else { !f.optional && !has_default_val.get(f.name.as_str()).copied().unwrap_or(false) };
        let ft = resolve_pyi_type_node(&f.type_ann, type_env, tp_set, Some(self_ref));
        FieldSpec::new(f.name.clone(), ft, req, false)
    }).collect()
}
