//! Declaration checking (`FuncDef`, `ClassDef`, `InterfaceDef`) split into Pass 1 header and Pass 2 body.

use std::collections::BTreeSet;

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::constraints::infer_orderable_tps;
use crate::analysis::decls::dataclass::{is_dc_dec, refresh_class_bases};
use crate::analysis::decls::dec_apply::{apply_decorators, update_decorated_method};
use crate::analysis::decls::decl_bind::{has_dec_name, make_class_def_id, prop_dec_target, resolve_func_type_with_specs};
use crate::analysis::decls::gen_check::{body_has_yield, gen_needs_return_check, is_stub_only_body, prepare_gen_ctx};
use crate::analysis::decls::overload_bind::{is_overload_dec, resolve_tp_specs};
use crate::analysis::decls::inherit_check::{check_class_bases, check_inheritance, check_prop_accessor};
use crate::analysis::expr::check::check_expr;
use crate::analysis::init::check_class_init;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::narrowing::block_terminates_with_never;
use crate::analysis::scope::checks::collect_fn_local_decls;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::{check_block, check_stmt};
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Stmt, StmtKind};
use crate::types::format::{format_type, format_type_pair};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{FuncType, ParamKind, Primitive, TType};

fn self_type_for(in_class: Option<&str>, ctx: &CheckContext) -> Option<TType>
{
    let cls_n = in_class?;
    if let Some(TType::Class(mut c)) = ctx.type_env.get(cls_n).cloned() { if !c.type_params.is_empty() && c.type_args.is_empty() { c.type_args = c.type_params.iter().map(|tp| TType::TypeVar { name: tp.clone(), bound: None }).collect(); c.type_params.clear(); } return Some(TType::Class(c)); }
    Some(TType::TypeRef(cls_n.to_string()))
}

fn resolve_fn_sig(stmt: &Stmt, ctx: &CheckContext, in_class: Option<&str>, class_tp: &[String], class_specs: &[crate::syntax::TypeParamSpec]) -> (FuncType, bool, bool, Option<String>, Option<String>)
{
    let StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, body, decorators, is_async, .. } = &stmt.kind else { unreachable!() };
    let (is_st, is_cl) = (has_dec_name(decorators, "staticmethod"), has_dec_name(decorators, "classmethod") || matches!(name.as_str(), "__init_subclass__" | "__class_getitem__"));
    let (setter_t, deleter_t) = (prop_dec_target(decorators, "setter"), prop_dec_target(decorators, "deleter"));
    let self_t = self_type_for(in_class, ctx);
    let mut cls_env = ctx.type_env.clone();
    if let Some(ref st) = self_t { cls_env.insert("Self".to_string(), st.clone()); }
    let extra_tp: BTreeSet<String> = class_tp.iter().cloned().collect();
    let mut ignored = Vec::new();
    let (_, _, cv) = resolve_tp_specs(class_specs, &cls_env, &mut ignored, &ctx.filename, &BTreeSet::new());
    for (k, v) in cv { cls_env.insert(k, v); }
    let mut fn_type = resolve_func_type_with_specs(name, type_params, type_param_specs, params, ret.as_ref(), *is_async, body_has_yield(body), is_st, is_cl, &cls_env, &mut ignored, &ctx.filename, self_t.as_ref(), &extra_tp);
    fn_type.orderable_tps = infer_orderable_tps(params, body, type_params);
    (fn_type, is_st, is_cl, setter_t, deleter_t)
}

/// Pass 1: validate function signature, defaults, `__init__` return rule (`#85`), and decorators.
pub(crate) fn check_func_header(stmt: &Stmt, ctx: &mut CheckContext, in_class: Option<&str>, class_tp: &[String]) { check_func_header_specs(stmt, ctx, in_class, class_tp, &[]); }

fn check_func_header_specs(stmt: &Stmt, ctx: &mut CheckContext, in_class: Option<&str>, class_tp: &[String], class_specs: &[crate::syntax::TypeParamSpec])
{
    let StmtKind::FuncDef { name, params, ret, decorators, is_async, is_private, .. } = &stmt.kind else { return; };
    let (mut fn_type, is_st, is_cl, setter_t, deleter_t) = resolve_fn_sig(stmt, ctx, in_class, class_tp, class_specs);
    let (is_ov, is_prop) = (is_overload_dec(decorators), has_dec_name(decorators, "property") || has_dec_name(decorators, "cached_property"));
    if in_class.is_none() && (is_st || is_cl || is_prop || setter_t.is_some() || deleter_t.is_some()) { ctx.span_error(stmt.span, "TY204", format!("Decorator on '{name}' is only valid on class methods")); }
    if in_class.is_some() && !is_st && params.is_empty() { ctx.span_error(stmt.span, "TY204", format!("Instance method '{name}' must declare 'self'")); }
    if in_class.is_some() && name == "__init__" { if *is_async { ctx.span_error(stmt.span, "TY204", "'__init__' cannot be async"); } if ret.is_some() && !matches!(resolve_type(&fn_type.ret, &ctx.type_env), TType::Primitive(Primitive::None)) { ctx.span_error(stmt.span, "TY204", format!("'__init__' must return None, got '{}'", format_type(&fn_type.ret))); } }
    check_prop_accessor(stmt, in_class, setter_t.as_deref(), deleter_t.as_deref(), params.len(), &fn_type.params, ctx);
    let allow_el_def = is_ov || has_dec_name(decorators, "abstractmethod");
    for (idx, p) in params.iter().enumerate()
    {
        if idx == 0 && in_class.is_some() && !is_st && (p.name == "self" || p.name == "cls") { continue; }
        if p.type_ann.is_none() { ctx.span_error(p.span, "TY201", format!("Parameter '{}' requires a type annotation", p.name)); }
        if let Some(def_expr) = &p.default { if allow_el_def && matches!(&def_expr.kind, crate::syntax::ast::ExprKind::Ellipsis) { continue; } let pt = &fn_type.params[idx].ty; let dt = check_expr(def_expr, ctx, Some(pt)); if !is_assignable(&dt, pt, &ctx.type_env) { let (sa, sb) = format_type_pair(&dt, pt, &ctx.type_env, &ctx.filename); ctx.expr_error(def_expr, "TY204", format!("Default value '{sa}' incompatible with '{sb}'")); } }
    }
    let omit_ret_ok = in_class.is_some() && (name == "__init__" || setter_t.is_some() || deleter_t.is_some());
    if ret.is_none() && !omit_ret_ok { ctx.span_error(stmt.span, "TY201", format!("Function '{name}' requires a return annotation")); }
    if is_ov { return; }
    if let Some(cls_n) = in_class { if let Some(TType::Class(c)) = ctx.type_env.get(cls_n) { if let Some((_, m)) = c.methods.iter().find(|(mn, _)| mn == name) { fn_type.overloads = m.overloads.clone(); } } }
    else if let Some(TType::Func(prev)) = ctx.scopes.lookup_local(ctx.scope, name).map(|s| &s.ty) { fn_type.overloads = prev.overloads.clone(); }
    if !fn_type.overloads.is_empty() { crate::analysis::decls::overload_check::check_overload_impl_compat(&fn_type.overloads, &fn_type, stmt.span, ctx); }
    let (final_ty, used_user) = apply_decorators(decorators, TType::Func(fn_type), ctx);
    if used_user
    {
        if let Some(cls_n) = in_class { update_decorated_method(cls_n, name, is_st, is_cl, &final_ty, ctx); }
        else { ctx.scopes.redefine(ctx.scope, Symbol::new(name, final_ty, SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private)); }
    }
    else if in_class.is_none() && *is_async { ctx.scopes.redefine(ctx.scope, Symbol::new(name, final_ty, SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private)); }
}

/// Pass 2: check a function or method body with full module-level visibility (`#103`).
pub(crate) fn check_func_body(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader, in_class: Option<&str>, class_tp: &[String]) { check_func_body_specs(stmt, ctx, loader, in_class, class_tp, &[]); }

fn check_func_body_specs(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader, in_class: Option<&str>, class_tp: &[String], class_specs: &[crate::syntax::TypeParamSpec])
{
    let StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, body, decorators, is_async, .. } = &stmt.kind else { return; };
    if is_overload_dec(decorators) || (is_stub_only_body(body) && has_dec_name(decorators, "abstractmethod")) { return; }
    let (fn_type, is_st, _is_cl, setter_t, deleter_t) = resolve_fn_sig(stmt, ctx, in_class, class_tp, class_specs);
    let self_t = self_type_for(in_class, ctx);
    let mut cls_env = ctx.type_env.clone();
    if let Some(st) = self_t { cls_env.insert("Self".to_string(), st); }
    let fn_scope = ctx.child_scope();
    let mut ignored = Vec::new();
    let (_, _, cls_vars) = resolve_tp_specs(class_specs, &cls_env, &mut ignored, &ctx.filename, &BTreeSet::new());
    let (_, _, local_vars) = resolve_tp_specs(type_param_specs, &cls_env, &mut ignored, &ctx.filename, &class_tp.iter().cloned().collect());
    for tp_name in class_tp.iter().chain(type_params.iter()) { cls_env.insert(tp_name.clone(), TType::TypeVar { name: tp_name.clone(), bound: None }); }
    for (k, v) in cls_vars.into_iter().chain(local_vars) { cls_env.insert(k, v); }
    for (p_node, p_type) in params.iter().zip(fn_type.params.iter())
    {
        let is_ps_arg = matches!(&p_type.ty, TType::TypeVar { name: tn, .. } if tn.ends_with(".args") || tn.ends_with(".kwargs"));
        let bound_t = match p_type.kind { _ if is_ps_arg => p_type.ty.clone(), ParamKind::VarArgs => TType::Tuple { elems: vec![p_type.ty.clone()], variadic: true }, ParamKind::KwArgs => TType::Dict(Box::new(TType::str()), Box::new(p_type.ty.clone())), _ => p_type.ty.clone() };
        if !ctx.scopes.define(fn_scope, Symbol::new(&p_node.name, bound_t, SymbolKind::Param, p_node.span.line, p_node.span.col, false)) { ctx.span_error(p_node.span, "TY101", format!("Duplicate parameter '{}'", p_node.name)); }
    }
    let omit_ret_ok = in_class.is_some() && (name == "__init__" || setter_t.is_some() || deleter_t.is_some());
    let ret_t = if ret.is_none() && omit_ret_ok { TType::none() } else if ret.is_some() { (*fn_type.ret).clone() } else { TType::Error };
    let is_gen = body_has_yield(body);
    let is_enum_init = name == "__init__" && in_class.is_some_and(|cid| matches!(ctx.type_env.get(cid), Some(TType::Class(c)) if c.enum_members.is_some()));
    let saved = ctx.enter_func(fn_scope, ret_t.clone(), in_class.map(str::to_string), cls_env);
    ctx.in_func = true; ctx.in_async = *is_async; ctx.in_staticmethod = is_st; ctx.in_enum_init = is_enum_init; ctx.fn_scope = fn_scope;
    ctx.fn_local_decls = collect_fn_local_decls(body); ctx.checking_top_level = false; ctx.flow.unassigned.clear();
    if is_gen { ctx.yield_ctx = Some(prepare_gen_ctx(name, stmt.span, &ret_t, ret.is_some(), *is_async, ctx)); }
    let mut outer_names = ctx.fn_local_decls.clone(); outer_names.extend(params.iter().map(|p| p.name.clone()));
    ctx.closure_flow = crate::analysis::effects::ClosureFlow::from_body(body, &outer_names, &ctx.module_deps.global_mutated);
    check_block(body, ctx, loader);
    if ret.is_some() && (!is_gen || gen_needs_return_check(&ret_t, *is_async, &ctx.type_env))
    {
        let res_ret = resolve_type(&ret_t, &ctx.type_env);
        if !matches!(res_ret, TType::Primitive(Primitive::None) | TType::Never | TType::Error) && !block_terminates_with_never(body, &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with)
        { ctx.span_error(stmt.span, "TY208", format!("Function '{name}' does not return on all paths")); }
    }
    ctx.exit_func(saved);
}

/// Pass 1: validate bases, decorators, method headers, and refresh class metadata.
pub(crate) fn check_class_header(stmt: &Stmt, ctx: &mut CheckContext) { check_class_header_with_bases(stmt, ctx, true); }

pub(crate) fn check_class_header_with_bases(stmt: &Stmt, ctx: &mut CheckContext, check_bases: bool)
{
    let StmtKind::ClassDef { name, type_params, type_param_specs, bases, body, decorators, is_private, .. } = &stmt.kind else { return; };
    let def_id = make_class_def_id(&ctx.filename, stmt.span, name);
    if check_bases { check_class_bases(name, &def_id, bases, type_params, ctx); }
    crate::analysis::decls::protocol_bind::check_class_keywords(stmt, ctx);
    for s in body { if matches!(&s.kind, StmtKind::FuncDef { .. }) { check_func_header_specs(s, ctx, Some(&def_id), type_params, type_param_specs); } }
    if let Some(TType::Class(mut cls_t)) = ctx.type_env.get(&def_id).cloned()
    {
        refresh_class_bases(&mut cls_t, &ctx.type_env);
        let ct = TType::Class(cls_t.clone());
        ctx.type_env.insert(def_id.clone(), ct.clone());
        if ctx.type_env.get(name).is_none_or(|t| matches!(t, TType::Class(c) if c.def_id == def_id) || matches!(t, TType::TypeRef(r) if r == &def_id)) { ctx.type_env.insert(name.clone(), ct.clone()); }
        ctx.scopes.redefine(ctx.scope, Symbol::new(name, TType::Type(Box::new(ct)), SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private));
        check_inheritance(stmt, &cls_t, ctx);
    }
    let init_val = ctx.scopes.lookup(ctx.scope, name).map(|s| s.ty.clone()).unwrap_or(TType::Unknown);
    let (final_ty, used_user) = apply_decorators(decorators, init_val, ctx);
    if used_user { ctx.scopes.redefine(ctx.scope, Symbol::new(name, final_ty, SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private)); }
}

/// Pass 1: check class-body field defaults and non-method statements in top-level order (`#114`, `#189`).
pub(crate) fn check_class_body_immediate(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::ClassDef { name, type_params, type_param_specs, body, .. } = &stmt.kind else { return; };
    let (tp, def_id) = (type_params.iter().cloned().collect::<BTreeSet<_>>(), make_class_def_id(&ctx.filename, stmt.span, name));
    let mut cls_env = ctx.type_env.clone();
    if let Some(st) = self_type_for(Some(&def_id), ctx) { cls_env.insert("Self".to_string(), st); }
    let cls_scope = ctx.child_scope();
    let prev_scope = std::mem::replace(&mut ctx.scope, cls_scope);
    let enum_self = match ctx.type_env.get(&def_id) { Some(t @ TType::Class(c)) if c.enum_members.is_some() => Some(t.clone()), _ => None };
    let is_enum = enum_self.is_some();
    for s in body
    {
        match &s.kind
        {
            StmtKind::VarDecl { name: fname, type_ann, value, is_private, .. } =>
            {
                let mut ignored = Vec::new();
                let ann_t = type_ann.as_ref().map(|a| resolve_type_node(a, &cls_env, &mut ignored, &ctx.filename, &tp, None));
                let vt = value.as_ref().map(|val| check_expr(val, ctx, ann_t.as_ref()));
                if let (Some(ref at), Some(ref vt), Some(val)) = (&ann_t, &vt, value) { if !is_assignable(vt, at, &ctx.type_env) { let (sa, sb) = format_type_pair(vt, at, &ctx.type_env, &ctx.filename); ctx.expr_error(val, "TY204", format!("Field '{fname}' expects '{sb}', got '{sa}'")); } }
                ctx.scopes.redefine(cls_scope, Symbol::new(fname, ann_t.or(vt).unwrap_or(TType::Unknown), SymbolKind::Let, s.span.line, s.span.col, *is_private));
            }
            StmtKind::Assign { target: crate::syntax::ast::Expr { kind: crate::syntax::ast::ExprKind::Name(mn), .. }, value, op: None } if is_enum =>
            {
                let vt = check_expr(value, ctx, None);
                if !mn.starts_with("__") { ctx.scopes.redefine(cls_scope, Symbol::new(mn, enum_self.clone().unwrap_or(vt), SymbolKind::Const, s.span.line, s.span.col, false)); }
            }
            StmtKind::FuncDef { name: mn, decorators, is_private, .. } => { let (ft, _, _, _, _) = resolve_fn_sig(s, ctx, Some(&def_id), type_params, type_param_specs); if !is_overload_dec(decorators) { ctx.scopes.redefine(cls_scope, Symbol::new(mn, TType::Func(ft), SymbolKind::Func, s.span.line, s.span.col, *is_private)); } }
            StmtKind::Pass | StmtKind::TypeAlias { .. } | StmtKind::InterfaceDef { .. } => {}
            _ => { let (pl, pf, pr) = (std::mem::replace(&mut ctx.loop_depth, 0), std::mem::replace(&mut ctx.in_func, false), ctx.ret_type.take()); check_stmt(s, ctx, loader); ctx.loop_depth = pl; ctx.in_func = pf; ctx.ret_type = pr; }
        }
    }
    ctx.scope = prev_scope;
}

/// Pass 2: check method bodies and `__init__` (`#65`, `#76`, `#99`, `#185`).
pub(crate) fn check_class_body(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let StmtKind::ClassDef { name, type_params, type_param_specs, body, decorators, .. } = &stmt.kind else { return; };
    let def_id = make_class_def_id(&ctx.filename, stmt.span, name);
    for s in body { if matches!(&s.kind, StmtKind::FuncDef { .. }) { check_func_body_specs(s, ctx, loader, Some(&def_id), type_params, type_param_specs); } }
    let has_dc = decorators.iter().any(|d| is_dc_dec(d, &ctx.dc_aliases));
    if let Some(TType::Class(cls_t)) = ctx.type_env.get(&def_id).cloned() { check_class_init(stmt, &cls_t, has_dc, ctx); }
}
