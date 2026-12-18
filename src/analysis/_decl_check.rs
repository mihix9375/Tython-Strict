//! Declaration checking (`FuncDef`, `ClassDef`, `InterfaceDef`) for Tython.

use std::collections::BTreeSet;

use crate::analysis::_decl_bind::{has_dec_name, prop_dec_target, resolve_func_type_full};
use crate::analysis::_inherit_check::{check_class_bases, check_inheritance};
use crate::analysis::_init_check::{check_class_init, collect_dataclass_info};
use crate::analysis::_scope_checks::collect_fn_local_decls;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::checker::apply_decorators;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::block_terminates_with_never;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{ParamKind, ParamType, Primitive, TType};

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

/// Check a `FuncDef` signature (`TY201`, `#40`), body (`#35`, `#48`), returns (`TY208`), and decorators (`#37`).
pub(crate) fn check_func_def(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader, in_class: Option<&str>, class_tp: &[String])
{
    let StmtKind::FuncDef { name, type_params, params, ret, body, decorators, is_async, is_private } = &stmt.kind else { return; };
    let (is_st, is_cl, is_prop) = (has_dec_name(decorators, "staticmethod"), has_dec_name(decorators, "classmethod"), has_dec_name(decorators, "property"));
    let (setter_t, deleter_t) = (prop_dec_target(decorators, "setter"), prop_dec_target(decorators, "deleter"));
    if in_class.is_none() && (is_st || is_cl || is_prop || setter_t.is_some() || deleter_t.is_some())
    {
        ctx.span_error(stmt.span, "TY204", format!("Decorator on '{name}' is only valid on class methods"));
    }
    if in_class.is_some() && !is_st && params.is_empty() { ctx.span_error(stmt.span, "TY204", format!("Instance method '{name}' must declare 'self'")); }

    let mut cls_env = ctx.type_env.clone();
    if let Some(c) = in_class { cls_env.insert("Self".to_string(), TType::TypeRef(c.to_string())); }
    let self_t = in_class.map(|c| TType::TypeRef(c.to_string()));
    let extra_tp: BTreeSet<String> = class_tp.iter().cloned().collect();
    let mut ignored = Vec::new();
    let fn_type = resolve_func_type_full(name, type_params, params, ret.as_ref(), *is_async, is_st, is_cl, &cls_env, &mut ignored, &ctx.filename, self_t.as_ref(), &extra_tp);
    check_prop_accessor(stmt, in_class, setter_t.as_deref(), deleter_t.as_deref(), params.len(), &fn_type.params, ctx);

    for (idx, p) in params.iter().enumerate()
    {
        if idx == 0 && in_class.is_some() && !is_st && (p.name == "self" || p.name == "cls") { continue; }
        if p.type_ann.is_none() { ctx.span_error(p.span, "TY201", format!("Parameter '{}' requires a type annotation", p.name)); }
        if let Some(def_expr) = &p.default
        {
            let pt = &fn_type.params[idx].ty;
            let dt = check_expr(def_expr, ctx, Some(pt));
            if !is_assignable(&dt, pt, &ctx.type_env) { ctx.expr_error(def_expr, "TY204", format!("Default value '{}' incompatible with '{}'", format_type(&dt), format_type(pt))); }
        }
    }
    let omit_ret_ok = in_class.is_some() && (name == "__init__" || setter_t.is_some() || deleter_t.is_some());
    if ret.is_none() && !omit_ret_ok { ctx.span_error(stmt.span, "TY201", format!("Function '{name}' requires a return annotation")); }

    let fn_scope = ctx.child_scope();
    for tp_name in class_tp.iter().chain(type_params.iter()) { cls_env.insert(tp_name.clone(), TType::TypeVar { name: tp_name.clone(), bound: None }); }
    for (p_node, p_type) in params.iter().zip(fn_type.params.iter())
    {
        let bound_t = match p_type.kind
        {
            ParamKind::VarArgs => TType::Tuple { elems: vec![p_type.ty.clone()], variadic: true },
            ParamKind::KwArgs => TType::Dict(Box::new(TType::str()), Box::new(p_type.ty.clone())),
            _ => p_type.ty.clone(),
        };
        if !ctx.scopes.define(fn_scope, Symbol::new(&p_node.name, bound_t, SymbolKind::Param, p_node.span.line, p_node.span.col, false))
        {
            ctx.span_error(p_node.span, "TY101", format!("Duplicate parameter '{}'", p_node.name));
        }
    }
    let ret_t = if ret.is_none() && omit_ret_ok { TType::none() } else if ret.is_some() { (*fn_type.ret).clone() } else { TType::Unknown };

    let saved = ctx.enter_func(fn_scope, ret_t.clone(), in_class.map(str::to_string), cls_env);
    ctx.in_func = true; ctx.in_async = *is_async; ctx.fn_scope = fn_scope;
    ctx.fn_local_decls = collect_fn_local_decls(body); ctx.checking_top_level = false; ctx.unassigned.clear();
    check_block(body, ctx, loader);
    if ret.is_some()
    {
        let res_ret = resolve_type(&ret_t, &ctx.type_env);
        if !matches!(res_ret, TType::Primitive(Primitive::None) | TType::Never)
            && !block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types)
        {
            ctx.span_error(stmt.span, "TY208", format!("Function '{name}' does not return on all paths"));
        }
    }
    ctx.exit_func(saved);

    let (final_ty, used_user) = apply_decorators(decorators, TType::Func(fn_type), ctx);
    if in_class.is_none() && (*is_async || used_user)
    {
        ctx.scopes.redefine(ctx.scope, Symbol::new(name, final_ty, SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private));
    }
    if in_class.is_none() && !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
}

fn check_prop_accessor(stmt: &Stmt, in_class: Option<&str>, setter_t: Option<&str>, deleter_t: Option<&str>, plen: usize, params: &[ParamType], ctx: &mut CheckContext)
{
    let Some(prop_n) = setter_t.or(deleter_t) else { return; };
    let Some(cls_n) = in_class else { return; };
    let Some(TType::Class(cls_t)) = ctx.type_env.get(cls_n) else { return; };
    let Some(prop) = cls_t.properties.iter().find(|p| p.name == prop_n) else
    {
        ctx.span_error(stmt.span, "TY204", format!("No @property '{prop_n}' defined on class '{cls_n}'")); return;
    };
    if setter_t.is_some()
    {
        if plen != 2 { ctx.span_error(stmt.span, "TY204", format!("Property setter '{prop_n}' must take (self, value)")); }
        else if let Some(vt) = params.get(1).map(|p| &p.ty)
        {
            if !is_assignable(&prop.ty, vt, &ctx.type_env) { ctx.span_error(stmt.span, "TY204", format!("Setter value '{}' incompatible with property '{}'", format_type(vt), format_type(&prop.ty))); }
        }
    }
}

/// Check a `ClassDef`'s bases (`#7`), inheritance (`#13`-`#15`), init (`#33`), dataclasses (`#49`/`#50`), and methods.
pub(crate) fn check_class_def(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::ClassDef { name, type_params, bases, methods, body, decorators, is_private, .. } = &stmt.kind else { return; };
    check_class_bases(name, bases, type_params, ctx);
    let has_dc = decorators.iter().any(|d| is_named_dec(d, "dataclass"));
    let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
    if let Some(TType::Class(mut cls_t)) = ctx.type_env.get(name).cloned()
    {
        let (dc_params, inh_frozen) = collect_dataclass_info(&cls_t, &ctx.type_env);
        if inh_frozen && !cls_t.is_frozen
        {
            cls_t.is_frozen = true;
            let ct = TType::Class(cls_t.clone());
            ctx.type_env.insert(name.clone(), ct.clone());
            ctx.scopes.redefine(ctx.scope, Symbol::new(name, TType::Type(Box::new(ct)), SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private));
        }
        if has_dc && !has_init { ctx.dataclass_params.insert(name.clone(), dc_params); }
        check_inheritance(stmt, &cls_t, ctx);
        check_class_init(stmt, &cls_t, has_dc, ctx);
    }

    let tp: BTreeSet<String> = type_params.iter().cloned().collect();
    let mut cls_env = ctx.type_env.clone();
    cls_env.insert("Self".to_string(), TType::TypeRef(name.clone()));
    for s in body
    {
        match &s.kind
        {
            StmtKind::FuncDef { .. } => check_func_def(s, ctx, loader, Some(name), type_params),
            StmtKind::VarDecl { name: fname, type_ann: Some(ann), value: Some(val), .. } =>
            {
                let mut ignored = Vec::new();
                let ann_t = resolve_type_node(ann, &cls_env, &mut ignored, &ctx.filename, &tp, None);
                let vt = check_expr(val, ctx, Some(&ann_t));
                if !is_assignable(&vt, &ann_t, &ctx.type_env) { ctx.expr_error(val, "TY204", format!("Field '{fname}' expects '{}', got '{}'", format_type(&ann_t), format_type(&vt))); }
            }
            _ => {}
        }
    }
    ctx.runtime_defined.insert(name.clone());
    let init_val = ctx.scopes.lookup(ctx.scope, name).map(|s| s.ty.clone()).unwrap_or(TType::Unknown);
    let (final_ty, used_user) = apply_decorators(decorators, init_val, ctx);
    if used_user { ctx.scopes.redefine(ctx.scope, Symbol::new(name, final_ty, SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private)); }
}

pub(crate) fn is_named_dec(dec: &Expr, name: &str) -> bool
{
    match &dec.kind { ExprKind::Name(id) => id == name, ExprKind::Call { func, .. } => matches!(&func.kind, ExprKind::Name(id) if id == name), _ => false }
}
