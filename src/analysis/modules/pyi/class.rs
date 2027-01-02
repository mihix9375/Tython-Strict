//! Function, class, Protocol, TypedDict, Enum, and `@overload` extraction for `.pyi` stubs (`#288`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::decls::decl_bind::make_class_def_id;
use crate::analysis::decls::overload_bind::is_overload_dec;
use crate::analysis::decls::sig::{has_dec_name, map_param_kind, prop_dec_target};
use crate::analysis::modules::pyi::cond::flatten_pyi_stmts;
use crate::analysis::modules::pyi::types::{expr_chain, resolve_pyi_type_node, strip_typing_prefix, type_node_base_name};
use crate::analysis::scope::SymbolKind;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, ParamNode, Stmt, StmtKind, SubscriptSlice, TypeNode};
use crate::syntax::token::Span;
use crate::types::subst::collect_type_vars;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType, TypedDictShape};

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_pyi_func(
    name: &str, type_params: &[String], params: &[ParamNode], ret: Option<&TypeNode>,
    is_async: bool, is_static: bool, is_cls: bool,
    type_env: &TypeEnv, known_tv: &BTreeSet<String>, tv_bounds: &HashMap<String, (Vec<TType>, bool)>, self_type: Option<&TType>,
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
        resolved_params.push(ParamType::with_kind(p.name.clone(), pt, p.default.is_some(), map_param_kind(p.kind)));
    }
    let ret_t = if let Some(r) = ret { resolve_pyi_type_node(r, type_env, &tp, self_type) }
    else if self_type.is_some() && name == "__init__" { TType::none() }
    else { TType::Unknown };
    let mut eff_tp = type_params.to_vec();
    let mut used = Vec::new();
    for p in &resolved_params { collect_type_vars(&p.ty, &mut used); }
    collect_type_vars(&ret_t, &mut used);
    let mut bounds_out = Vec::new();
    for tv in used
    {
        if known_tv.contains(&tv) && !eff_tp.contains(&tv) { eff_tp.push(tv.clone()); }
        if let Some((bs, is_c)) = tv_bounds.get(&tv) { bounds_out.push((tv, bs.clone(), *is_c)); }
    }
    FuncType { params: resolved_params, ret: Box::new(ret_t), type_params: eff_tp, is_async, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: bounds_out }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_pyi_class(
    name: &str, type_params: &[String], bases: &[Expr], fields: &[InterfaceField],
    methods: &[Stmt], body: &[Stmt], decorators: &[Expr], type_env: &TypeEnv,
    known_tv: &BTreeSet<String>, tv_bounds: &HashMap<String, (Vec<TType>, bool)>, filename: &str, span: Span,
) -> (TType, SymbolKind)
{
    let base_names: Vec<String> = bases.iter().map(base_expr_head).collect();
    let gen_tp = extract_generic_params(bases);
    let eff_tp = if !type_params.is_empty() { type_params.to_vec() } else { gen_tp };
    let mut tp_set = known_tv.clone();
    tp_set.extend(eff_tp.iter().cloned());
    let def_id = make_class_def_id(filename, span, name);
    let self_ref = TType::TypeRef(def_id.clone());

    let flat_body = flatten_pyi_stmts(body);
    let active_methods: Vec<&Stmt> = flat_body.iter().copied().filter(|s| matches!(&s.kind, StmtKind::FuncDef { .. })).collect();
    let use_methods: Vec<&Stmt> = if active_methods.is_empty() { methods.iter().collect() } else { active_methods };
    let owned_methods: Vec<Stmt> = use_methods.iter().map(|s| (*s).clone()).collect();
    let owned_body: Vec<Stmt> = flat_body.iter().map(|s| (*s).clone()).collect();

    if base_names.iter().any(|b| b == "TypedDict")
    {
        let td_fields = extract_fields(fields, &owned_body, type_env, &tp_set, &self_ref, true);
        return (TType::TypedDict(TypedDictShape { name: Some(name.to_string()), fields: td_fields }), SymbolKind::TypeAlias);
    }
    let mut all_fields = fields.to_vec();
    all_fields.extend(crate::analysis::decls::init_fields::collect_init_ann_interface_fields(&owned_methods, fields));
    let attrs = extract_fields(&all_fields, &owned_body, type_env, &tp_set, &self_ref, false);
    let (mut resolved_methods, mut properties) = (Vec::<(String, FuncType)>::new(), Vec::<PropertySpec>::new());
    let (mut static_methods, mut class_methods, mut abstract_methods) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut ov_map: HashMap<String, Vec<FuncType>> = HashMap::new();
    for m in &owned_methods
    {
        let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, decorators: md, is_async, .. } = &m.kind else { continue; };
        let (is_st, is_cl) = (has_dec_name(md, "staticmethod"), has_dec_name(md, "classmethod"));
        if has_dec_name(md, "abstractmethod") { abstract_methods.insert(mn.clone()); }
        let fn_t = resolve_pyi_func(mn, mtp, params, ret.as_ref(), *is_async, is_st, is_cl, type_env, &tp_set, tv_bounds, Some(&self_ref));
        if is_overload_dec(md)
        {
            let entry = ov_map.entry(mn.clone()).or_default();
            entry.push(fn_t.clone());
            let mut shell = fn_t; shell.overloads = entry.clone();
            if let Some((_, slot)) = resolved_methods.iter_mut().find(|(k, _)| k == mn) { *slot = shell; }
            else { resolved_methods.push((mn.clone(), shell)); }
            if is_st { static_methods.insert(mn.clone()); }
            if is_cl { class_methods.insert(mn.clone()); }
            continue;
        }
        if has_dec_name(md, "property") || has_dec_name(md, "cached_property")
        {
            properties.push(PropertySpec { name: mn.clone(), ty: (*fn_t.ret).clone(), has_setter: false, setter_ty: None, is_private: false });
            continue;
        }
        if let Some(pn) = prop_dec_target(md, "setter") { if let Some(p) = properties.iter_mut().find(|p| p.name == pn) { p.has_setter = true; p.setter_ty = fn_t.params.get(1).map(|x| x.ty.clone()); } continue; }
        if prop_dec_target(md, "deleter").is_some() { continue; }
        if ov_map.contains_key(mn) { continue; }
        if is_st { static_methods.insert(mn.clone()); }
        if is_cl { class_methods.insert(mn.clone()); }
        resolved_methods.push((mn.clone(), fn_t));
    }
    if base_names.iter().any(|b| b == "Protocol")
    {
        return (TType::Interface(InterfaceType { name: name.to_string(), attrs, methods: resolved_methods, type_params: eff_tp, tp_defaults: Vec::new(), tp_bounds: Vec::new() }), SymbolKind::Interface);
    }
    let is_dc = has_dec_name(decorators, "dataclass");
    let match_args = if is_dc { Some(attrs.iter().map(|a| a.name.clone()).collect()) } else { None };
    if is_dc && !resolved_methods.iter().any(|(mn, _)| mn == "__init__")
    {
        let mut init_ps = vec![ParamType::new("self", self_ref, false)];
        init_ps.extend(attrs.iter().map(|a| ParamType::new(a.name.clone(), a.ty.clone(), !a.required || a.has_default)));
        resolved_methods.push(("__init__".into(), FuncType::simple(init_ps, TType::none())));
    }
    let kept: Vec<String> = base_names.into_iter().filter(|b| !b.is_empty() && b != "object" && b != "Generic").collect();
    let base_types = kept.iter().filter_map(|b| type_env.get(b).cloned()).collect();
    let mut cls = ClassType
    {
        def_id, name: name.to_string(), attrs, methods: resolved_methods, bases: kept, base_types,
        type_params: eff_tp, type_args: Vec::new(), private_methods: BTreeSet::new(), properties, static_methods,
        class_methods, is_frozen: false, is_dataclass: is_dc, is_ordered: false, match_args, unsafe_hash: false, dc_eq: true, abstract_methods,
        tp_defaults: Vec::new(), tp_bounds: Vec::new(), enum_members: None, is_enum_flag: false,
    };
    let fake_stmt = Stmt { id: 0, span, kind: StmtKind::ClassDef { name: name.to_string(), type_params: Vec::new(), type_param_specs: Vec::new(), bases: bases.to_vec(), keywords: Vec::new(), fields: fields.to_vec(), methods: owned_methods, body: owned_body, decorators: decorators.to_vec(), is_private: false } };
    crate::analysis::decls::legacy_bind::finalize_special_class(&fake_stmt, bases, &mut cls, type_env, &mut Vec::new(), filename);
    (TType::Class(cls), SymbolKind::Class)
}

fn base_expr_head(expr: &Expr) -> String
{
    let head = match &expr.kind { ExprKind::Subscript { value, .. } => expr_chain(value).unwrap_or_default(), _ => expr_chain(expr).unwrap_or_default() };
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
            match &idx.kind { ExprKind::Name(n) => out.push(n.clone()), ExprKind::Tuple(vs) => for v in vs { if let ExprKind::Name(n) = &v.kind { out.push(n.clone()); } }, _ => {} }
        }
    }
    out
}

fn extract_fields(fields: &[InterfaceField], body: &[Stmt], type_env: &TypeEnv, tp_set: &BTreeSet<String>, self_ref: &TType, is_typed_dict: bool) -> Vec<FieldSpec>
{
    let mut has_def_val: HashMap<&str, bool> = HashMap::new();
    for stmt in body { if let StmtKind::VarDecl { name, value, .. } = &stmt.kind { has_def_val.insert(name.as_str(), value.is_some()); } }
    fields.iter().map(|f|
    {
        let base = type_node_base_name(&f.type_ann);
        let has_def = f.optional || has_def_val.get(f.name.as_str()).copied().unwrap_or(false);
        let req = if is_typed_dict { !f.optional && base != "NotRequired" } else { !f.optional };
        let ft = resolve_pyi_type_node(&f.type_ann, type_env, tp_set, Some(self_ref));
        FieldSpec::with_default(f.name.clone(), ft, req, false, has_def)
    }).collect()
}
