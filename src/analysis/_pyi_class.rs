//! Function, class, Protocol, and TypedDict extraction for `.pyi` stubs.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_pyi_types::{
    expr_chain, resolve_pyi_type_node, strip_typing_prefix, type_node_base_name,
};
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{
    Expr, ExprKind, InterfaceField, ParamKind as AstPK, ParamNode, Stmt, StmtKind, SubscriptSlice,
    TypeNode,
};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    ClassType, FieldSpec, FuncType, InterfaceType, ParamKind, ParamType, PropertySpec, TType,
    TypedDictShape,
};

fn map_pk(k: AstPK) -> ParamKind
{
    match k
    {
        AstPK::PosOnly => ParamKind::PosOnly, AstPK::PosOrKw => ParamKind::PosOrKw,
        AstPK::VarArgs => ParamKind::VarArgs, AstPK::KwOnly => ParamKind::KwOnly, AstPK::KwArgs => ParamKind::KwArgs,
    }
}

fn has_dec(decs: &[Expr], name: &str) -> bool
{
    decs.iter().any(|d| match &d.kind
    {
        ExprKind::Name(id) => id == name,
        ExprKind::Attribute { attr, .. } => attr == name,
        ExprKind::Call { func, .. } => expr_chain(func).is_some_and(|c| c == name || c.ends_with(&format!(".{name}"))),
        _ => false,
    })
}

fn prop_attr_dec(decs: &[Expr], kind: &str) -> Option<String>
{
    decs.iter().find_map(|d| match &d.kind
    {
        ExprKind::Attribute { value, attr } if attr == kind =>
        {
            if let ExprKind::Name(p) = &value.kind { Some(p.clone()) } else { None }
        }
        _ => None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_pyi_func(
    name: &str, type_params: &[String], params: &[ParamNode], ret: Option<&TypeNode>,
    is_async: bool, is_static: bool, is_cls: bool,
    type_env: &TypeEnv, known_tv: &BTreeSet<String>, self_type: Option<&TType>,
) -> FuncType
{
    let mut tp = known_tv.clone();
    tp.extend(type_params.iter().cloned());
    let mut resolved_params = Vec::with_capacity(params.len());
    for (idx, p) in params.iter().enumerate()
    {
        let pt = if idx == 0 && !is_static && self_type.is_some() && (p.name == "self" || p.name == "cls") && p.type_ann.is_none()
        {
            let st = self_type.cloned().unwrap_or(TType::Unknown);
            if is_cls { TType::Type(Box::new(st)) } else { st }
        }
        else if let Some(ann) = &p.type_ann { resolve_pyi_type_node(ann, type_env, &tp, self_type) }
        else { TType::Unknown };
        resolved_params.push(ParamType::with_kind(p.name.clone(), pt, p.default.is_some(), map_pk(p.kind)));
    }
    let ret_t = if let Some(r) = ret { resolve_pyi_type_node(r, type_env, &tp, self_type) }
    else if self_type.is_some() && name == "__init__" { TType::none() }
    else { TType::Unknown };
    FuncType { params: resolved_params, ret: Box::new(ret_t), type_params: type_params.to_vec(), is_async, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_pyi_class(
    name: &str, type_params: &[String], bases: &[Expr], fields: &[InterfaceField],
    methods: &[Stmt], body: &[Stmt], decorators: &[Expr], type_env: &TypeEnv, known_tv: &BTreeSet<String>,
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
    let (mut resolved_methods, mut properties) = (Vec::new(), Vec::<PropertySpec>::new());
    let (mut static_methods, mut class_methods) = (BTreeSet::new(), BTreeSet::new());
    for m in methods
    {
        let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, decorators: md, is_async, .. } = &m.kind else { continue; };
        let (is_st, is_cl) = (has_dec(md, "staticmethod"), has_dec(md, "classmethod"));
        let fn_t = resolve_pyi_func(mn, mtp, params, ret.as_ref(), *is_async, is_st, is_cl, type_env, &tp_set, Some(&self_ref));
        if has_dec(md, "property")
        {
            properties.push(PropertySpec { name: mn.clone(), ty: (*fn_t.ret).clone(), has_setter: false, setter_ty: None, is_private: false });
            continue;
        }
        if let Some(pn) = prop_attr_dec(md, "setter")
        {
            if let Some(p) = properties.iter_mut().find(|p| p.name == pn)
            {
                p.has_setter = true;
                p.setter_ty = fn_t.params.get(1).map(|x| x.ty.clone());
            }
            continue;
        }
        if prop_attr_dec(md, "deleter").is_some() { continue; }
        if is_st { static_methods.insert(mn.clone()); }
        if is_cl { class_methods.insert(mn.clone()); }
        resolved_methods.push((mn.clone(), fn_t));
    }
    if base_names.iter().any(|b| b == "Protocol")
    {
        return (TType::Interface(InterfaceType { name: name.to_string(), attrs, methods: resolved_methods, type_params: eff_tp }), SymbolKind::Interface);
    }
    let is_dc = has_dec(decorators, "dataclass");
    let match_args = if is_dc { Some(attrs.iter().map(|a| a.name.clone()).collect()) } else { None };
    if is_dc && !resolved_methods.iter().any(|(mn, _)| mn == "__init__")
    {
        let mut init_ps = vec![ParamType::new("self", self_ref, false)];
        init_ps.extend(attrs.iter().map(|a| ParamType::new(a.name.clone(), a.ty.clone(), !a.required || a.has_default)));
        resolved_methods.push(("__init__".into(), FuncType { params: init_ps, ret: Box::new(TType::none()), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() }));
    }
    let kept: Vec<String> = base_names.into_iter().filter(|b| !b.is_empty() && b != "object" && b != "Generic").collect();
    let base_types = kept.iter().filter_map(|b| type_env.get(b).cloned()).collect();
    (
        TType::Class(ClassType
        {
            name: name.to_string(), attrs, methods: resolved_methods, bases: kept, base_types,
            type_params: eff_tp, type_args: Vec::new(), private_methods: BTreeSet::new(), properties, static_methods,
            class_methods, is_frozen: false, is_dataclass: is_dc, is_ordered: false, match_args, unsafe_hash: false, dc_eq: true,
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
    fields: &[InterfaceField], body: &[Stmt], type_env: &TypeEnv,
    tp_set: &BTreeSet<String>, self_ref: &TType, is_typed_dict: bool,
) -> Vec<FieldSpec>
{
    let mut has_def_val: HashMap<&str, bool> = HashMap::new();
    for stmt in body
    {
        if let StmtKind::VarDecl { name, value, .. } = &stmt.kind { has_def_val.insert(name.as_str(), value.is_some()); }
    }
    fields.iter().map(|f|
    {
        let base = type_node_base_name(&f.type_ann);
        let has_def = f.optional || has_def_val.get(f.name.as_str()).copied().unwrap_or(false);
        let req = if is_typed_dict { !f.optional && base != "NotRequired" } else { !f.optional };
        let ft = resolve_pyi_type_node(&f.type_ann, type_env, tp_set, Some(self_ref));
        FieldSpec::with_default(f.name.clone(), ft, req, false, has_def)
    }).collect()
}
