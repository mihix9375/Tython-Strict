//! Declaration checking (`FuncDef`, `ClassDef`, `InterfaceDef`) for Tython.

use std::collections::BTreeSet;

use crate::analysis::binder::bind_resolve_func_type;
use crate::analysis::builtins::{lookup_builtin_value, BUILTIN_DECORATORS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::block_terminates;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt_check::check_block;
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{ParamType, Primitive, TType};

/// Validate parameter and return annotations on `InterfaceDef` methods (`TY201`).
pub(crate) fn check_interface_def(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::InterfaceDef { methods, .. } = &stmt.kind else { return; };
    for m in methods
    {
        for (idx, p) in m.params.iter().enumerate()
        {
            if idx == 0 && (p.name == "self" || p.name == "cls") { continue; }
            if p.type_ann.is_none()
            {
                ctx.span_error(p.span, "TY201", format!("Parameter '{}' of method '{}' requires a type annotation", p.name, m.name));
            }
        }
        if m.ret.is_none() && m.name != "__init__"
        {
            ctx.span_error(m.span, "TY201", format!("Method '{}' requires a return annotation", m.name));
        }
    }
}

/// Check a `FuncDef` signature (`TY201`), body, and missing returns (`TY208`).
pub(crate) fn check_func_def(
    stmt: &Stmt,
    ctx: &mut CheckContext,
    loader: &mut ModuleLoader,
    in_class: Option<&str>,
    class_tp: &[String],
)
{
    let StmtKind::FuncDef { name, type_params, params, ret, body, decorators, .. } = &stmt.kind else { return; };
    check_decorators(decorators, ctx);
    let self_t = in_class.map(|c| TType::TypeRef(c.to_string()));
    let extra_tp: BTreeSet<String> = class_tp.iter().cloned().collect();
    let mut ignored = Vec::new();
    let fn_type = bind_resolve_func_type(
        name, type_params, params, ret.as_ref(), &ctx.type_env, &mut ignored, &ctx.filename,
        self_t.as_ref(), &extra_tp,
    );
    for (idx, p) in params.iter().enumerate()
    {
        if idx == 0 && in_class.is_some() && (p.name == "self" || p.name == "cls") { continue; }
        if p.type_ann.is_none()
        {
            ctx.span_error(p.span, "TY201", format!("Parameter '{}' requires a type annotation", p.name));
        }
        if let Some(def_expr) = &p.default
        {
            let pt = &fn_type.params[idx].ty;
            let dt = check_expr(def_expr, ctx, Some(pt));
            if !is_assignable(&dt, pt, &ctx.type_env)
            {
                ctx.expr_error(def_expr, "TY204", format!("Default value '{}' incompatible with '{}'", format_type(&dt), format_type(pt)));
            }
        }
    }
    let is_init = in_class.is_some() && name == "__init__";
    if ret.is_none() && !is_init
    {
        ctx.span_error(stmt.span, "TY201", format!("Function '{name}' requires a return annotation"));
    }

    let fn_scope = ctx.child_scope();
    let mut local_env = ctx.type_env.clone();
    for tp_name in class_tp.iter().chain(type_params.iter())
    {
        local_env.insert(tp_name.clone(), TType::TypeVar { name: tp_name.clone(), bound: None });
    }
    for (p_node, p_type) in params.iter().zip(fn_type.params.iter())
    {
        let sym = Symbol::new(&p_node.name, p_type.ty.clone(), SymbolKind::Param, p_node.span.line, p_node.span.col, false);
        if !ctx.scopes.define(fn_scope, sym)
        {
            ctx.span_error(p_node.span, "TY101", format!("Duplicate parameter '{}'", p_node.name));
        }
    }
    let ret_t = if ret.is_none() && is_init { TType::none() }
    else if ret.is_some() { (*fn_type.ret).clone() }
    else { TType::Unknown };

    let saved = ctx.enter_func(fn_scope, ret_t.clone(), in_class.map(str::to_string), local_env);
    check_block(body, ctx, loader);
    if ret.is_some()
    {
        let res_ret = resolve_type(&ret_t, &ctx.type_env);
        if !matches!(res_ret, TType::Primitive(Primitive::None) | TType::Never)
            && !block_terminates(body, &ctx.exhausted_matches)
        {
            ctx.span_error(stmt.span, "TY208", format!("Function '{name}' does not return on all paths"));
        }
    }
    ctx.exit_func(saved);
}

/// Check a `ClassDef`'s decorators, field defaults, dataclass constructor, and methods.
pub(crate) fn check_class_def(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::ClassDef { name, type_params, methods, body, decorators, .. } = &stmt.kind else { return; };
    check_decorators(decorators, ctx);
    let has_dc = decorators.iter().any(|d| is_named_dec(d, "dataclass"));
    let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
    if has_dc && !has_init
    {
        if let Some(TType::Class(cls_t)) = ctx.type_env.get(name)
        {
            let dc_params = cls_t.attrs.iter().map(|a| ParamType
            {
                name: a.name.clone(),
                ty: a.ty.clone(),
                has_default: !a.required,
            }).collect();
            ctx.dataclass_params.insert(name.clone(), dc_params);
        }
    }
    let tp: BTreeSet<String> = type_params.iter().cloned().collect();
    for s in body
    {
        match &s.kind
        {
            StmtKind::FuncDef { .. } => check_func_def(s, ctx, loader, Some(name), type_params),
            StmtKind::VarDecl { name: fname, type_ann: Some(ann), value: Some(val), .. } =>
            {
                let mut ignored = Vec::new();
                let ann_t = resolve_type_node(ann, &ctx.type_env, &mut ignored, &ctx.filename, &tp, None);
                let vt = check_expr(val, ctx, Some(&ann_t));
                if !is_assignable(&vt, &ann_t, &ctx.type_env)
                {
                    ctx.expr_error(val, "TY204", format!("Field '{fname}' expects '{}', got '{}'", format_type(&ann_t), format_type(&vt)));
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn is_named_dec(dec: &Expr, name: &str) -> bool
{
    match &dec.kind
    {
        ExprKind::Name(id) => id == name,
        ExprKind::Call { func, .. } => matches!(&func.kind, ExprKind::Name(id) if id == name),
        _ => false,
    }
}

fn check_decorators(decorators: &[Expr], ctx: &mut CheckContext)
{
    for dec in decorators
    {
        if let ExprKind::Name(id) = &dec.kind
        {
            if BUILTIN_DECORATORS.contains(&id.as_str())
                || ctx.lookup_var(id).is_some()
                || lookup_builtin_value(id).is_some()
            {
                continue;
            }
        }
        if let ExprKind::Call { func, args, keywords } = &dec.kind
        {
            if let ExprKind::Name(id) = &func.kind
            {
                if BUILTIN_DECORATORS.contains(&id.as_str())
                {
                    for a in args { check_expr(a, ctx, None); }
                    for (_, kv) in keywords { check_expr(kv, ctx, None); }
                    continue;
                }
            }
        }
        check_expr(dec, ctx, None);
    }
}
