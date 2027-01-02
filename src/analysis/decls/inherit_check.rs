//! Inheritance soundness checks (`#13`, `#14`, `#15`, `#33`, `#110`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::type_subst::{collect_base_bundle, collect_concrete_bundle};
use crate::syntax::ast::{Stmt, StmtKind};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::mro::compute_c3_mro_names;
use crate::types::struct_sub::{func_assignable, strip_self_for};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv, VisitedSet};
use crate::types::typesys::{ClassType, FieldSpec, ParamType, TType};

pub(crate) use crate::analysis::decls::base_bind::check_class_bases;

/// Validate parameter and return annotations on `InterfaceDef` methods (`TY201`).
pub(crate) fn check_interface_def(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::InterfaceDef { methods, .. } = &stmt.kind else { return; };
    for m in methods
    {
        for (idx, p) in m.params.iter().enumerate()
        {
            if idx == 0 && (p.name == "self" || p.name == "cls") { continue; }
            if p.type_ann.is_none() { ctx.span_error(p.span, "TY201", format!("Parameter '{}' of method '{}' requires a type annotation", p.name, m.name)); }
        }
        if m.ret.is_none() && m.name != "__init__" { ctx.span_error(m.span, "TY201", format!("Method '{}' requires a return annotation", m.name)); }
    }
}

/// Validate `@prop.setter` and `@prop.deleter` against an existing `@property`.
pub(super) fn check_prop_accessor(stmt: &Stmt, in_class: Option<&str>, setter_t: Option<&str>, deleter_t: Option<&str>, plen: usize, params: &[ParamType], ctx: &mut CheckContext)
{
    let Some(prop_n) = setter_t.or(deleter_t) else { return; };
    let Some(cls_n) = in_class else { return; };
    let Some(cls_t) = ctx.type_env.get(cls_n).and_then(|t| match t { TType::Class(c) => Some(c), _ => None }) else { return; };
    let Some(prop) = cls_t.properties.iter().find(|p| p.name == prop_n) else { ctx.span_error(stmt.span, "TY204", format!("No @property '{prop_n}' defined on class '{}'", cls_t.name)); return; };
    if setter_t.is_some()
    {
        if plen != 2 { ctx.span_error(stmt.span, "TY204", format!("Property setter '{prop_n}' must take (self, value)")); }
        else if let Some(vt) = params.get(1).map(|p| &p.ty)
        {
            if !is_assignable(&prop.ty, vt, &ctx.type_env) { ctx.span_error(stmt.span, "TY204", format!("Setter value '{}' incompatible with property '{}'", format_type(vt), format_type(&prop.ty))); }
        }
    }
}

fn has_cycle(target_id: &str, ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>) -> bool
{
    let TType::Class(c) = resolve_type(ty, env) else { return false; };
    if c.def_id == target_id { return true; }
    if !seen.insert(c.def_id.clone()) { return false; }
    if !c.base_types.is_empty() { return c.base_types.iter().any(|bt| has_cycle(target_id, bt, env, seen)); }
    c.bases.iter().any(|bn| has_cycle(target_id, &TType::TypeRef(bn.clone()), env, seen))
}

/// Enforce inheritance soundness (`#13` overrides, `#14` field invariance, `#15` privacy, `#33` interfaces, `#110` field/method).
pub(crate) fn check_inheritance(stmt: &Stmt, cls: &ClassType, ctx: &mut CheckContext)
{
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(cls, &ctx.type_env)
    {
        let start_len = ctx.diagnostics.len();
        for v in &vars { check_inheritance(stmt, v, ctx); }
        let tail = ctx.diagnostics.split_off(start_len);
        for d in tail { if !ctx.diagnostics[start_len..].contains(&d) { ctx.diagnostics.push(d); } }
        return;
    }
    let StmtKind::ClassDef { methods, fields, .. } = &stmt.kind else { return; };
    let mut seen = BTreeSet::new();
    let cyclic = if !cls.base_types.is_empty() { cls.base_types.iter().any(|bt| has_cycle(&cls.def_id, bt, &ctx.type_env, &mut seen)) }
    else { cls.bases.iter().any(|bn| has_cycle(&cls.def_id, &TType::TypeRef(bn.clone()), &ctx.type_env, &mut seen)) };
    if cyclic { ctx.span_error(stmt.span, "TY204", format!("Circular inheritance involving class '{}'", cls.name)); return; }
    if let Err(mro_err) = compute_c3_mro_names(cls, &ctx.type_env)
    {
        ctx.span_error(stmt.span, "TY204", mro_err);
        return;
    }

    let m_spans: HashMap<&str, Span> = methods.iter().filter_map(|m| match &m.kind { StmtKind::FuncDef { name, .. } => Some((name.as_str(), m.span)), _ => None }).collect();
    let f_spans: HashMap<&str, Span> = fields.iter().map(|f| (f.name.as_str(), f.span)).collect();
    let base_b = collect_base_bundle(cls, &ctx.type_env);
    let mut vis = VisitedSet::new();

    for (mn, c_fn) in &cls.methods
    {
        let sp = m_spans.get(mn.as_str()).copied().unwrap_or(stmt.span);
        if mn != "__init__" && (base_b.attrs.contains_key(mn) || base_b.properties.contains_key(mn))
        {
            ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' cannot override base field or property", cls.name));
        }
        if mn != "__init__" { if let Some(p_fn) = base_b.methods.get(mn)
        {
            let (cs, cc, ps, pc) = (cls.static_methods.contains(mn), cls.class_methods.contains(mn), base_b.static_methods.contains(mn), base_b.class_methods.contains(mn));
            let self_ty = TType::Class(cls.clone());
            let c_un = match crate::types::unfold::unfold_self_type(&TType::Func(strip_self_for(c_fn, cs)), &self_ty, &cls.name) { TType::Func(f) => f, _ => strip_self_for(c_fn, cs) };
            let p_un = match crate::types::unfold::unfold_self_type(&TType::Func(strip_self_for(p_fn, ps)), &self_ty, &cls.name) { TType::Func(f) => f, _ => strip_self_for(p_fn, ps) };
            if cs != ps || cc != pc { ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' changes static/classmethod kind", cls.name)); }
            else if !func_assignable(&c_un, &p_un, &ctx.type_env, &mut vis)
            {
                ctx.span_error(sp, "TY204", format!("Method '{mn}' in '{}' incompatible with base signature", cls.name));
            }
        } }
        if base_b.methods.contains_key(mn) && !base_b.private_methods.contains(mn) && cls.private_methods.contains(mn)
        {
            ctx.span_error(sp, "TY211", format!("Cannot override public method '{mn}' as private in '{}'", cls.name));
        }
    }
    for cf in &cls.attrs
    {
        let sp = f_spans.get(cf.name.as_str()).copied().unwrap_or(stmt.span);
        if base_b.methods.contains_key(&cf.name)
        {
            ctx.span_error(sp, "TY204", format!("Field '{}' in '{}' cannot override base method", cf.name, cls.name));
        }
        if let Some(pf) = base_b.attrs.get(&cf.name)
        {
            if !pf.is_private && cf.is_private { ctx.span_error(sp, "TY211", format!("Cannot redeclare public field '{}' as private", cf.name)); }
            let inv_ok = (cls.enum_members.is_some() && cf.name == "value") || is_assignable(&pf.ty, &cf.ty, &ctx.type_env);
            if !is_assignable(&cf.ty, &pf.ty, &ctx.type_env) || !inv_ok || (pf.required && !cf.required)
            {
                ctx.span_error(sp, "TY204", format!("Field '{}' in '{}' incompatible with base field '{}'", cf.name, cls.name, format_type(&pf.ty)));
            }
        }
    }
    for cp in &cls.properties
    {
        let sp = m_spans.get(cp.name.as_str()).copied().unwrap_or(stmt.span);
        if base_b.methods.contains_key(&cp.name)
        {
            ctx.span_error(sp, "TY204", format!("Property '{}' in '{}' cannot override base method", cp.name, cls.name));
        }
        if let Some(pp) = base_b.properties.get(&cp.name)
        {
            if !pp.is_private && cp.is_private { ctx.span_error(sp, "TY211", format!("Cannot override public property '{}' as private", cp.name)); }
            if !is_assignable(&cp.ty, &pp.ty, &ctx.type_env) || (pp.has_setter && !cp.has_setter)
            {
                ctx.span_error(sp, "TY204", format!("Property '{}' in '{}' incompatible with base property", cp.name, cls.name));
            }
        }
        if let Some(pf) = base_b.attrs.get(&cp.name)
        {
            if !pf.is_private && cp.is_private { ctx.span_error(sp, "TY211", format!("Cannot override public field '{}' as private property", cp.name)); }
            let set_ok = cp.has_setter && is_assignable(&pf.ty, cp.setter_ty.as_ref().unwrap_or(&cp.ty), &ctx.type_env);
            if !is_assignable(&cp.ty, &pf.ty, &ctx.type_env) || (!pf.is_private && !cls.is_frozen && !set_ok)
            {
                ctx.span_error(sp, "TY204", format!("Property '{}' in '{}' incompatible with mutable base field", cp.name, cls.name));
            }
        }
    }
    check_interface_bases(stmt.span, cls, ctx);
}

fn check_interface_bases(span: Span, cls: &ClassType, ctx: &mut CheckContext)
{
    let b = collect_concrete_bundle(&TType::Class(cls.clone()), &ctx.type_env);
    let mut vis = VisitedSet::new();
    let base_ts: Vec<TType> = if !cls.base_types.is_empty() { cls.base_types.clone() }
    else { cls.bases.iter().map(|n| resolve_type(&TType::TypeRef(n.clone()), &ctx.type_env)).collect() };
    for bt in base_ts
    {
        let TType::Interface(iface) = resolve_type(&bt, &ctx.type_env) else { continue; };
        for ia in &iface.attrs
        {
            let found = b.attrs.get(&ia.name).filter(|a| !a.is_private).cloned()
                .or_else(|| b.properties.get(&ia.name).filter(|p| !p.is_private).map(|p| FieldSpec::new(&p.name, p.ty.clone(), true, false)));
            let Some(cf) = found else { ctx.span_error(span, "TY204", format!("Class '{}' must implement interface '{}' field '{}'", cls.name, iface.name, ia.name)); continue; };
            if !is_assignable(&cf.ty, &ia.ty, &ctx.type_env) || !is_assignable(&ia.ty, &cf.ty, &ctx.type_env) || (ia.required && !cf.required)
            {
                ctx.span_error(span, "TY204", format!("Field '{}' in '{}' does not match interface '{}'", ia.name, cls.name, iface.name));
            }
        }
        for (im_n, im_fn) in &iface.methods
        {
            let Some(cm_fn) = b.methods.get(im_n).filter(|_| !b.private_methods.contains(im_n)) else { ctx.span_error(span, "TY204", format!("Class '{}' must implement interface '{}' method '{im_n}'", cls.name, iface.name)); continue; };
            if !func_assignable(&strip_self_for(cm_fn, b.static_methods.contains(im_n)), &strip_self_for(im_fn, false), &ctx.type_env, &mut vis)
            {
                ctx.span_error(span, "TY204", format!("Method '{im_n}' in '{}' incompatible with interface '{}'", cls.name, iface.name));
            }
        }
    }
}
