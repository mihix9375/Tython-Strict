//! Resolution of function, interface, and class declaration ASTs for the binder.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::decls::base_bind::resolve_class_bases;
use crate::analysis::decls::dataclass::{extract_match_args, is_dc_dec, is_frozen_dc, parse_dc_field, DcAliases};
use crate::analysis::decls::gen_check::{body_has_yield, is_stub_only_body};
use crate::analysis::decls::overload_bind::{apply_bounds_to_type, attach_overload_or_finalize, is_overload_dec, report_missing_overload_impls, resolve_tp_specs};
pub(crate) use crate::analysis::decls::sig::{has_dec_name, map_param_kind, prop_dec_target};
use crate::analysis::type_resolve::{is_imported_dc_marker, resolve_type_node};
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, InterfaceMethod, ParamNode, Stmt, StmtKind, TypeNode};
use crate::syntax::token::Span;
use crate::syntax::TypeParamSpec;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType};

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
        else { TType::Error };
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
    resolve_func_type_with_specs(name, fn_tp, &[], params, ret, is_async, false, is_st, is_cl, env, diags, filename, self_t, extra_tp)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_func_type_with_specs(
    name: &str, fn_tp: &[String], tp_specs: &[TypeParamSpec], params: &[ParamNode], ret: Option<&TypeNode>,
    is_async: bool, is_gen: bool, is_st: bool, is_cl: bool, env: &TypeEnv, diags: &mut Vec<Diagnostic>,
    filename: &str, self_t: Option<&TType>, extra_tp: &BTreeSet<String>,
) -> FuncType
{
    let mut tp = extra_tp.clone(); tp.extend(fn_tp.iter().cloned());
    let (tp_bounds, _, local_vars) = resolve_tp_specs(tp_specs, env, diags, filename, extra_tp);
    let mut fn_env = env.clone(); for (k, v) in local_vars { fn_env.insert(k, v); }
    let ps: Vec<ParamType> = resolve_params_flags(params, &fn_env, diags, filename, &tp, self_t, is_st, is_cl).into_iter().map(|mut p| { p.ty = apply_bounds_to_type(&p.ty, &tp_bounds); p }).collect();
    let raw_ret = if let Some(r) = ret { resolve_type_node(r, &fn_env, diags, filename, &tp, None) } else if self_t.is_some() && name == "__init__" { TType::none() } else { TType::Unknown };
    let ret_t = apply_bounds_to_type(&raw_ret, &tp_bounds);
    let mut ft = FuncType { params: ps, ret: Box::new(ret_t), type_params: fn_tp.to_vec(), is_async: is_async && !is_gen, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds };
    crate::analysis::decls::legacy_bind::collect_legacy_tvs_for_fn(&mut ft, &fn_env, extra_tp);
    ft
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
        (m.name.clone(), FuncType::simple(ps, rt))
    }).collect();
    InterfaceType { name: name.to_string(), attrs, methods: ms, type_params: type_params.to_vec(), tp_defaults: Vec::new(), tp_bounds: Vec::new() }
}

/// Build a canonical class definition identity unique across modules and lexical scopes.
pub(crate) fn make_class_def_id(filename: &str, span: Span, name: &str) -> String
{
    let canon = crate::analysis::module_loader::real_file_path(Some(filename))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| filename.to_string());
    format!("{canon}#{}:{}:{name}", span.line, span.col)
}

/// Resolve a `StmtKind::ClassDef` into a `ClassType` (8-arg signature).
#[allow(clippy::too_many_arguments)]
pub fn resolve_class(
    name: &str, type_params: &[String], bases: &[Expr], fields: &[InterfaceField],
    methods: &[Stmt], type_env: &TypeEnv, diagnostics: &mut Vec<Diagnostic>, filename: &str,
) -> ClassType
{
    resolve_class_full(name, type_params, &[], bases, fields, methods, &[], &[], type_env, diagnostics, filename, Span::point(1, 1), None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_class_full(
    name: &str, tp_list: &[String], tp_specs: &[TypeParamSpec], bases: &[Expr], fields: &[InterfaceField], methods: &[Stmt],
    body: &[Stmt], decorators: &[Expr], type_env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
    span: Span, aliases: Option<&DcAliases>,
) -> ClassType
{
    let tp: BTreeSet<String> = tp_list.iter().cloned().collect();
    let (tp_bounds, tp_defaults, local_vars) = resolve_tp_specs(tp_specs, type_env, diags, filename, &BTreeSet::new());
    let def_id = make_class_def_id(filename, span, name);
    let self_ref = TType::TypeRef(def_id.clone());
    let (base_names, base_types) = resolve_class_bases(bases, type_env, diags, filename, &tp);
    let mut cls_env = type_env.clone(); for (k, v) in local_vars { cls_env.insert(k, v); }
    cls_env.insert("Self".to_string(), TType::TypeRef("__Self__".into())); cls_env.insert(name.to_string(), self_ref.clone());
    for s in body { if let StmtKind::ClassDef { name: nn, .. } = &s.kind { let nd = make_class_def_id(filename, s.span, nn); cls_env.insert(nn.clone(), TType::TypeRef(nd.clone())); cls_env.insert(format!("{name}.{nn}"), TType::TypeRef(nd)); } }
    let mut var_defs: HashMap<&str, bool> = HashMap::new();
    let (mut dc_flags, mut match_args) = (HashMap::<&str, (bool, Option<bool>, bool)>::new(), None);
    for s in body
    {
        match &s.kind
        {
            StmtKind::VarDecl { name: vn, value, .. } =>
            {
                if vn == "__match_args__" { match_args = value.as_ref().and_then(extract_match_args); }
                let (d, i, k, c) = value.as_ref().map_or((false, true, None, true), |v| parse_dc_field(v, aliases));
                var_defs.insert(vn.as_str(), d); dc_flags.insert(vn.as_str(), (i, k, c));
            }
            StmtKind::Assign { target, value, op: None } if matches!(&target.kind, ExprKind::Name(n) if n == "__match_args__") =>
                match_args = extract_match_args(value),
            _ => {}
        }
    }
    let mut after_kw_only = false;
    let mut attrs = Vec::with_capacity(fields.len());
    for f in fields
    {
        let ann_base = match &f.type_ann { TypeNode::Named { name: n, .. } => n.as_str(), _ => "" };
        if is_imported_dc_marker(ann_base, "KW_ONLY", type_env) { if after_kw_only { diags.push(Diagnostic::error(filename, f.span.line, f.span.col, "TY204", format!("KW_ONLY can only be specified once in class '{name}'"))); } after_kw_only = true; continue; }
        let is_init_var = is_imported_dc_marker(ann_base, "InitVar", type_env);
        let is_cv = crate::analysis::decls::namedtuple::is_classvar_type_node(&f.type_ann).is_some();
        let has_def = is_cv || f.optional || var_defs.get(f.name.as_str()).copied().unwrap_or(false);
        let (di, dk, cmp) = if is_cv { (false, None, false) } else { dc_flags.get(f.name.as_str()).copied().unwrap_or((true, None, true)) };
        let eff_kw = dk.or(if after_kw_only { Some(true) } else { None });
        attrs.push(FieldSpec { name: f.name.clone(), ty: resolve_type_node(&f.type_ann, &cls_env, diags, filename, &tp, None), required: is_cv || !f.optional, is_private: f.is_private, has_default: has_def, dc_init: di, dc_kw_only: eff_kw, dc_compare: cmp, dc_init_only: is_init_var, is_class_var: is_cv });
    }
    for s in body { if let StmtKind::VarDecl { name: vn, type_ann: None, value: Some(val), is_private, .. } = &s.kind { if !attrs.iter().any(|a| a.name == *vn) { let ct = crate::analysis::decls::protocol_bind::infer_class_const_type(val, &cls_env); attrs.push(FieldSpec { name: vn.clone(), ty: ct, required: true, is_private: *is_private, has_default: true, dc_init: false, dc_kw_only: None, dc_compare: false, dc_init_only: false, is_class_var: true }); } } }
    let (mut res_ms, mut props, mut pending_ov) = (Vec::new(), Vec::<PropertySpec>::new(), HashMap::<String, Vec<FuncType>>::new());
    let (mut priv_ms, mut stat_ms, mut cls_ms, mut abs_ms, mut abs_stub_ms) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for m in methods
    {
        let StmtKind::FuncDef { name: mn, type_params: mtp, type_param_specs: mtps, params, ret, body: mb, decorators: md, is_async, is_private, .. } = &m.kind else { continue; };
        let (is_st, is_cl) = (has_dec_name(md, "staticmethod"), has_dec_name(md, "classmethod") || matches!(mn.as_str(), "__init_subclass__" | "__class_getitem__"));
        if has_dec_name(md, "abstractmethod") { abs_ms.insert(mn.clone()); if is_stub_only_body(mb) { abs_stub_ms.insert(mn.clone()); } }
        let fn_t = resolve_func_type_with_specs(mn, mtp, mtps, params, ret.as_ref(), *is_async, body_has_yield(mb), is_st, is_cl, &cls_env, diags, filename, Some(&self_ref), &tp);
        if is_overload_dec(md) { attach_overload_or_finalize(&mut pending_ov, mn, true, fn_t); continue; }
        let Some(fn_t) = attach_overload_or_finalize(&mut pending_ov, mn, false, fn_t) else { continue; };
        if has_dec_name(md, "property") || has_dec_name(md, "cached_property") { props.push(PropertySpec { name: mn.clone(), ty: (*fn_t.ret).clone(), has_setter: false, setter_ty: None, is_private: *is_private }); continue; }
        if let Some(pn) = prop_dec_target(md, "setter") { if let Some(p) = props.iter_mut().find(|p| p.name == pn) { p.has_setter = true; p.setter_ty = fn_t.params.get(1).map(|x| x.ty.clone()); } continue; }
        if prop_dec_target(md, "deleter").is_some() { continue; }
        if *is_private { priv_ms.insert(mn.clone()); } if is_st { stat_ms.insert(mn.clone()); } if is_cl { cls_ms.insert(mn.clone()); }
        res_ms.push((mn.clone(), fn_t));
    }
    report_missing_overload_impls(&pending_ov, methods, filename, diags);
    let default_dc = DcAliases::default();
    let has_dc = decorators.iter().any(|d| is_dc_dec(d, aliases.unwrap_or(&default_dc)));
    crate::analysis::decls::init_fields::append_init_ann_fields(methods, &mut attrs, &cls_env, diags, filename, &tp, has_dc);
    crate::analysis::decls::init_fields::bind_nested_classes(name, body, &mut attrs, &mut cls_env, diags, filename, aliases);
    let own_frozen = is_frozen_dc(decorators, aliases.unwrap_or(&default_dc));
    let is_frozen = own_frozen || base_types.iter().any(|bt| matches!(resolve_type(bt, type_env), TType::Class(bc) if bc.is_frozen));
    ClassType
    {
        def_id, name: name.to_string(), attrs, methods: res_ms, bases: base_names, base_types, type_params: tp_list.to_vec(),
        type_args: Vec::new(), private_methods: priv_ms, properties: props, static_methods: stat_ms, class_methods: cls_ms,
        is_frozen, is_dataclass: false, is_ordered: false, match_args, unsafe_hash: false, dc_eq: true, abstract_methods: abs_ms, abstract_stub_methods: abs_stub_ms,
        tp_defaults, tp_bounds, enum_members: None, is_enum_flag: false, is_newtype: false,
    }
}
