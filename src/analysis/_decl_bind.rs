//! Resolution of function, interface, and class declaration ASTs for the binder.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_base_bind::resolve_class_bases;
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{
    Expr, ExprKind, InterfaceField, InterfaceMethod, ParamKind as AstPK, ParamNode, Stmt, StmtKind,
    TypeNode,
};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{
    ClassType, FieldSpec, FuncType, InterfaceType, ParamKind, ParamType, PropertySpec, TType,
};

pub(crate) fn map_param_kind(k: AstPK) -> ParamKind
{
    match k { AstPK::PosOnly => ParamKind::PosOnly, AstPK::PosOrKw => ParamKind::PosOrKw, AstPK::VarArgs => ParamKind::VarArgs, AstPK::KwOnly => ParamKind::KwOnly, AstPK::KwArgs => ParamKind::KwArgs }
}
pub(crate) fn has_dec_name(decs: &[Expr], name: &str) -> bool
{
    decs.iter().any(|d| match &d.kind { ExprKind::Name(id) => id == name, ExprKind::Call { func, .. } => matches!(&func.kind, ExprKind::Name(id) if id == name), _ => false })
}
pub(crate) fn prop_dec_target(decs: &[Expr], kind: &str) -> Option<String>
{
    decs.iter().find_map(|d| match &d.kind { ExprKind::Attribute { value, attr } if attr == kind => if let ExprKind::Name(p) = &value.kind { Some(p.clone()) } else { None }, _ => None })
}

fn is_frozen_dc(decs: &[Expr]) -> bool
{
    decs.iter().any(|d| matches!(&d.kind, ExprKind::Call { func, keywords, .. }
        if matches!(&func.kind, ExprKind::Name(id) if id == "dataclass")
        && keywords.iter().any(|(k, v)| k.as_deref() == Some("frozen") && matches!(&v.kind, ExprKind::Bool(true)))))
}

/// Resolve parameter AST nodes into `ParamType` entries.
pub fn resolve_params(
    params: &[ParamNode], type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>,
    filename: &str, type_params: &BTreeSet<String>, self_type: Option<&TType>,
) -> Vec<ParamType>
{
    resolve_params_flags(params, type_env, diagnostics, filename, type_params, self_type, false, false)
}

#[allow(clippy::too_many_arguments)]
fn resolve_params_flags(
    params: &[ParamNode], env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
    tp: &BTreeSet<String>, self_t: Option<&TType>, is_st: bool, is_cl: bool,
) -> Vec<ParamType>
{
    params.iter().enumerate().map(|(i, p)|
    {
        let ty = if i == 0 && !is_st && self_t.is_some() && matches!(p.name.as_str(), "self" | "cls") && p.type_ann.is_none()
        {
            let st = self_t.cloned().unwrap_or(TType::Unknown);
            if is_cl { TType::Type(Box::new(st)) } else { st }
        }
        else if let Some(ann) = &p.type_ann { resolve_type_node(ann, env, diags, filename, tp, None) }
        else { TType::Unknown };
        ParamType::with_kind(p.name.clone(), ty, p.default.is_some(), map_param_kind(p.kind))
    }).collect()
}

/// Resolve a `StmtKind::FuncDef` signature into a `FuncType` (9-arg signature preserved).
#[allow(clippy::too_many_arguments)]
pub fn resolve_func_type(
    name: &str, fn_tp: &[String], params: &[ParamNode], ret: Option<&TypeNode>,
    env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str, self_t: Option<&TType>, extra_tp: &BTreeSet<String>,
) -> FuncType
{
    resolve_func_type_full(name, fn_tp, params, ret, false, false, false, env, diags, filename, self_t, extra_tp)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_func_type_full(
    name: &str, fn_tp: &[String], params: &[ParamNode], ret: Option<&TypeNode>, is_async: bool,
    is_st: bool, is_cl: bool, env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
    self_t: Option<&TType>, extra_tp: &BTreeSet<String>,
) -> FuncType
{
    let mut tp = extra_tp.clone(); tp.extend(fn_tp.iter().cloned());
    let ps = resolve_params_flags(params, env, diags, filename, &tp, self_t, is_st, is_cl);
    let ret_t = if let Some(r) = ret { resolve_type_node(r, env, diags, filename, &tp, None) }
    else if self_t.is_some() && name == "__init__" { TType::none() } else { TType::Unknown };
    FuncType { params: ps, ret: Box::new(ret_t), type_params: fn_tp.to_vec(), is_async, any_params: false, is_lru_wrapped: false }
}

/// Resolve a `StmtKind::InterfaceDef` into an `InterfaceType`.
pub fn resolve_interface(
    name: &str, type_params: &[String], fields: &[InterfaceField], methods: &[InterfaceMethod],
    type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>, filename: &str,
) -> InterfaceType
{
    let tp: BTreeSet<String> = type_params.iter().cloned().collect();
    let self_ref = TType::TypeRef(name.to_string());
    let mut env = type_env.clone(); env.insert("Self".to_string(), self_ref.clone());
    let attrs = fields.iter().map(|f| FieldSpec::with_default(f.name.clone(), resolve_type_node(&f.type_ann, &env, diagnostics, filename, &tp, None), !f.optional, false, f.optional)).collect();
    let ms = methods.iter().map(|m|
    {
        let ps = resolve_params(&m.params, &env, diagnostics, filename, &tp, Some(&self_ref));
        let rt = m.ret.as_ref().map_or(TType::Unknown, |r| resolve_type_node(r, &env, diagnostics, filename, &tp, None));
        (m.name.clone(), FuncType { params: ps, ret: Box::new(rt), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false })
    }).collect();
    InterfaceType { name: name.to_string(), attrs, methods: ms, type_params: type_params.to_vec() }
}

/// Resolve a `StmtKind::ClassDef` into a `ClassType` (8-arg signature).
#[allow(clippy::too_many_arguments)]
pub fn resolve_class(
    name: &str, type_params: &[String], bases: &[Expr], fields: &[InterfaceField],
    methods: &[Stmt], type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>, filename: &str,
) -> ClassType
{
    resolve_class_full(name, type_params, bases, fields, methods, &[], &[], type_env, diagnostics, filename)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_class_full(
    name: &str, tp_list: &[String], bases: &[Expr], fields: &[InterfaceField], methods: &[Stmt],
    body: &[Stmt], decorators: &[Expr], type_env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> ClassType
{
    let tp: BTreeSet<String> = tp_list.iter().cloned().collect();
    let self_ref = TType::TypeRef(name.to_string());
    let mut cls_env = type_env.clone(); cls_env.insert("Self".to_string(), self_ref.clone());
    let mut var_defs: HashMap<&str, bool> = HashMap::new();
    let (mut dc_flags, mut match_args) = (HashMap::<&str, (bool, bool)>::new(), None);
    for s in body
    {
        match &s.kind
        {
            StmtKind::VarDecl { name: vn, value, .. } =>
            {
                if vn == "__match_args__" { match_args = value.as_ref().and_then(extract_match_args); }
                let (d, i, k) = value.as_ref().map_or((false, true, false), parse_dc_field);
                var_defs.insert(vn.as_str(), d); dc_flags.insert(vn.as_str(), (i, k));
            }
            StmtKind::Assign { target, value, op: None } if matches!(&target.kind, ExprKind::Name(n) if n == "__match_args__") =>
                match_args = extract_match_args(value),
            _ => {}
        }
    }
    let attrs = fields.iter().map(|f|
    {
        let has_def = f.optional || var_defs.get(f.name.as_str()).copied().unwrap_or(false);
        let (di, dk) = dc_flags.get(f.name.as_str()).copied().unwrap_or((true, false));
        FieldSpec { name: f.name.clone(), ty: resolve_type_node(&f.type_ann, &cls_env, diags, filename, &tp, None), required: !f.optional, is_private: f.is_private, has_default: has_def, dc_init: di, dc_kw_only: dk }
    }).collect();
    let (mut res_ms, mut props) = (Vec::new(), Vec::<PropertySpec>::new());
    let (mut priv_ms, mut stat_ms, mut cls_ms) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for m in methods
    {
        let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, decorators: md, is_async, is_private, .. } = &m.kind else { continue; };
        let (is_st, is_cl) = (has_dec_name(md, "staticmethod"), has_dec_name(md, "classmethod"));
        let fn_t = resolve_func_type_full(mn, mtp, params, ret.as_ref(), *is_async, is_st, is_cl, &cls_env, diags, filename, Some(&self_ref), &tp);
        if has_dec_name(md, "property") { props.push(PropertySpec { name: mn.clone(), ty: (*fn_t.ret).clone(), has_setter: false, setter_ty: None, is_private: *is_private }); continue; }
        if let Some(pn) = prop_dec_target(md, "setter") { if let Some(p) = props.iter_mut().find(|p| p.name == pn) { p.has_setter = true; p.setter_ty = fn_t.params.get(1).map(|x| x.ty.clone()); } continue; }
        if prop_dec_target(md, "deleter").is_some() { continue; }
        if *is_private { priv_ms.insert(mn.clone()); } if is_st { stat_ms.insert(mn.clone()); } if is_cl { cls_ms.insert(mn.clone()); }
        res_ms.push((mn.clone(), fn_t));
    }
    let (base_names, base_types) = resolve_class_bases(bases, type_env, diags, filename, &tp);
    let is_frozen = is_frozen_dc(decorators) || base_types.iter().any(|bt| matches!(resolve_type(bt, type_env), TType::Class(bc) if bc.is_frozen));
    ClassType
    {
        name: name.to_string(), attrs, methods: res_ms, bases: base_names, base_types, type_params: tp_list.to_vec(),
        type_args: Vec::new(), private_methods: priv_ms, properties: props, static_methods: stat_ms, class_methods: cls_ms,
        is_frozen, is_dataclass: false, is_ordered: false, match_args,
    }
}

fn parse_dc_field(val: &Expr) -> (bool, bool, bool)
{
    if let ExprKind::Call { func, keywords, .. } = &val.kind
    {
        let is_f = matches!(&func.kind, ExprKind::Name(id) if id == "field") || matches!(&func.kind, ExprKind::Attribute { attr, .. } if attr == "field");
        if is_f
        {
            let has_def = keywords.iter().any(|(k, _)| matches!(k.as_deref(), Some("default" | "default_factory")));
            let init = !keywords.iter().any(|(k, v)| k.as_deref() == Some("init") && matches!(&v.kind, ExprKind::Bool(false)));
            let kw_o = keywords.iter().any(|(k, v)| k.as_deref() == Some("kw_only") && matches!(&v.kind, ExprKind::Bool(true)));
            return (has_def, init, kw_o);
        }
    }
    (true, true, false)
}

fn extract_match_args(val: &Expr) -> Option<Vec<String>>
{
    let items = match &val.kind { ExprKind::Tuple(vs) | ExprKind::List(vs) => vs, _ => return None };
    items.iter().map(|it| match &it.kind { ExprKind::Str(s) => Some(s.clone()), _ => None }).collect()
}
