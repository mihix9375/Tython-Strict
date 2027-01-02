//! Statement checking dispatch, assignments, control flow, hoisting, and `try`/`with`.

pub(crate) mod assign;
pub(crate) mod assign_sub;
pub(crate) mod assign_union;
pub(crate) mod ctrl;
pub(crate) mod ctrl_hoist;
pub(crate) mod try_star;
pub(crate) mod try_with;
pub(crate) mod var_unpack;

use std::collections::BTreeSet;

use crate::analysis::binder::bind_import;
use crate::analysis::decls::decl_bind::resolve_func_type_with_specs;
use crate::analysis::decls::gen_check::body_has_yield;
use crate::analysis::builtins::EXCEPTION_NAMES;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::constraints::infer_orderable_tps;
use crate::analysis::decls::dataclass::{is_dc_dec, synthesize_dataclass};
use crate::analysis::decls::decl_bind::{make_class_def_id, resolve_class_full};
use crate::analysis::decls::decl_check::{check_class_body, check_class_body_immediate, check_class_header_with_bases, check_func_body, check_func_header};
use crate::analysis::decls::inherit_check::{check_class_bases, check_interface_def};
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::runtime_checks::check_truthy;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::modules::untyped_probe::has_unguarded_alias_cycle;
use crate::analysis::narrowing::combine_facts;
use crate::analysis::pattern_match::check_match_stmt;
use crate::analysis::scope::checks::{check_global, check_nonlocal};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::assign::{check_assign, check_assign_chain, check_del_target, check_var_decl};
use crate::analysis::stmt::ctrl::{check_for_stmt, check_if_stmt, check_while_stmt};
use crate::analysis::stmt::try_with::{check_try_stmt, check_with_stmt};
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, Primitive, TType};

/// Check a sequence of statements, propagating early-exit narrowing facts.
pub fn check_block(stmts: &[Stmt], ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    let prev = ctx.in_unreachable;
    for stmt in stmts
    {
        check_stmt(stmt, ctx, loader);
        if !ctx.in_unreachable && crate::analysis::narrowing::block_terminates_with_never(std::slice::from_ref(stmt), &ctx.exhausted_matches, &ctx.expr_types, &ctx.can_suppress_with)
        { ctx.in_unreachable = true; }
    }
    ctx.in_unreachable = prev;
}

/// Check a single Tython statement and update `ctx`.
pub fn check_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    match &stmt.kind
    {
        StmtKind::VarDecl { name, type_ann: Some(ann), value: Some(val), is_private, .. } if crate::analysis::expr::call_stdlib::is_type_alias_ann(ann) => { if !ctx.type_env.contains_key(name) { if let Some(tn) = crate::analysis::decls::base_bind::expr_to_type_node(val) { let r = resolve_type_node(&tn, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &BTreeSet::new(), Some(name)); ctx.type_env.insert(name.clone(), r.clone()); ctx.scopes.define(ctx.scope, Symbol::new(name, r, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private)); } } if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); } }
        StmtKind::VarDecl { .. } => check_var_decl(stmt, ctx),
        StmtKind::VarUnpack { .. } => crate::analysis::stmt::var_unpack::check_var_unpack(stmt, ctx),
        StmtKind::AnnAssign { .. } => crate::analysis::stmt::var_unpack::check_ann_assign(stmt, ctx),
        StmtKind::Assign { target: Expr { kind: ExprKind::Name(an), .. }, value, op: None }
            if crate::analysis::decls::legacy_bind::try_bind_special_assign(an, value, stmt.span, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename) =>
            { if !ctx.in_func { ctx.runtime_defined.insert(an.clone()); } }
        StmtKind::Assign { .. } => check_assign(stmt, ctx),
        StmtKind::AssignChain { targets, value } => check_assign_chain(targets, value, stmt.span, ctx),
        StmtKind::Return { value } => crate::analysis::stmt::var_unpack::check_return(value.as_ref(), stmt, ctx),
        StmtKind::Raise { exc, cause } => check_raise(exc.as_ref(), cause.as_ref(), ctx),
        StmtKind::Assert { test, msg } => check_assert(test, msg.as_ref(), ctx),
        StmtKind::Del { targets } => for t in targets { check_del_target(t, ctx); },
        StmtKind::Global(names) => { check_global(names, stmt.span, ctx); ctx.fn_explicit_outer.extend(names.iter().cloned()); }
        StmtKind::Nonlocal(names) => { check_nonlocal(names, stmt.span, ctx); ctx.fn_explicit_outer.extend(names.iter().cloned()); }
        StmtKind::ExprStmt(expr) => { check_expr(expr, ctx, None); }
        StmtKind::If { .. } => check_if_stmt(stmt, ctx, loader),
        StmtKind::While { .. } => check_while_stmt(stmt, ctx, loader),
        StmtKind::For { .. } => check_for_stmt(stmt, ctx, loader),
        StmtKind::Try { .. } => check_try_stmt(stmt, ctx, loader),
        StmtKind::With { .. } => check_with_stmt(stmt, ctx, loader),
        StmtKind::Match { .. } => check_match_stmt(stmt, ctx, loader),
        StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, body, decorators, is_async, is_private, .. } =>
        {
            let is_ov = crate::analysis::decls::overload_bind::is_overload_dec(decorators);
            let prev_ovs = match ctx.scopes.lookup_local(ctx.scope, name).map(|s| &s.ty) { Some(TType::Func(pf)) => pf.overloads.clone(), _ => Vec::new() };
            let need_def = is_ov || ctx.scopes.lookup_local(ctx.scope, name).is_none() || !prev_ovs.is_empty();
            if need_def
            {
                let empty_tp = BTreeSet::new(); let mut ignored = Vec::new();
                let mut fn_t = resolve_func_type_with_specs(name, type_params, type_param_specs, params, ret.as_ref(), *is_async, body_has_yield(body), false, false, &ctx.type_env, &mut ignored, &ctx.filename, None, &empty_tp);
                fn_t.orderable_tps = infer_orderable_tps(params, body, type_params);
                if is_ov { let mut ovs = prev_ovs; let mut shell = fn_t.clone(); ovs.push(fn_t); shell.overloads = ovs; ctx.scopes.redefine(ctx.scope, Symbol::new(name, TType::Func(shell), SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private)); }
                else { fn_t.overloads = prev_ovs; ctx.scopes.redefine(ctx.scope, Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private)); }
            }
            if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
            check_func_header(stmt, ctx, None, &[]); check_func_body(stmt, ctx, loader, None, &[]);
        }
        StmtKind::ClassDef { name, type_params, type_param_specs, bases, keywords, fields, methods, body, decorators, is_private, .. } =>
        {
            if crate::analysis::decls::protocol_bind::is_protocol_base(bases, &ctx.type_env)
            {
                let iface = crate::analysis::decls::protocol_bind::build_protocol_interface(name, type_params, type_param_specs, bases, fields, methods, body, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename);
                ctx.type_env.insert(name.clone(), iface.clone()); ctx.scopes.define(ctx.scope, Symbol::new(name, iface, SymbolKind::Interface, stmt.span.line, stmt.span.col, *is_private)); if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); } return;
            }
            if crate::analysis::decls::namedtuple::is_typeddict_base(bases, &ctx.type_env)
            {
                let td = crate::analysis::decls::namedtuple::build_typeddict_class(name, bases, keywords, fields, body, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename);
                ctx.type_env.insert(name.clone(), td.clone());
                ctx.scopes.define(ctx.scope, Symbol::new(name, TType::Type(Box::new(td)), SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private));
                if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
                return;
            }
            let mut need_bases = true;
            if ctx.scopes.lookup_local(ctx.scope, name).is_none()
            {
                let def_id = make_class_def_id(&ctx.filename, stmt.span, name);
                check_class_bases(name, &def_id, bases, type_params, ctx);
                need_bases = false;
                let mut cls_t = resolve_class_full(name, type_params, type_param_specs, bases, fields, methods, body, decorators, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, stmt.span, Some(&ctx.dc_aliases));
                let has_dc = decorators.iter().any(|d| is_dc_dec(d, &ctx.dc_aliases));
                let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
                synthesize_dataclass(stmt, &mut cls_t, has_dc, has_init, ctx);
                crate::analysis::decls::legacy_bind::finalize_special_class(stmt, bases, &mut cls_t, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename);
                let ct = TType::Class(cls_t);
                ctx.type_env.insert(def_id, ct.clone()); ctx.type_env.insert(name.clone(), ct.clone());
                ctx.scopes.define(ctx.scope, Symbol::new(name, TType::Type(Box::new(ct)), SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private));
            }
            if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
            check_class_header_with_bases(stmt, ctx, need_bases); check_class_body_immediate(stmt, ctx, loader); check_class_body(stmt, ctx, loader);
        }
        StmtKind::InterfaceDef { name, .. } => { if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); } check_interface_def(stmt, ctx); }
        StmtKind::TypeAlias { name, type_params, value, is_private, .. } =>
        {
            if !ctx.type_env.contains_key(name)
            {
                let tp: BTreeSet<String> = type_params.iter().cloned().collect();
                let mut resolved = resolve_type_node(value, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &tp, Some(name));
                if has_unguarded_alias_cycle(name, &resolved, &ctx.type_env)
                {
                    ctx.span_error(stmt.span, "TY102", format!("Type alias '{name}' refers to itself directly or through a union"));
                    resolved = TType::Error;
                }
                ctx.type_env.insert(name.clone(), resolved.clone());
                ctx.scopes.define(ctx.scope, Symbol::new(name, resolved, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private));
            }
            if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
        }
        StmtKind::Import { names } => { bind_import(stmt, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename, loader); if !ctx.in_func { for (n, al) in names { if n != "*" { ctx.runtime_defined.insert(al.clone().unwrap_or_else(|| n.split('.').next().unwrap_or(n).to_string())); } } } }
        StmtKind::ImportFrom { names, .. } => { bind_import(stmt, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename, loader); if !ctx.in_func { for (n, al) in names { if n != "*" { ctx.runtime_defined.insert(al.clone().unwrap_or_else(|| n.clone())); } } } }
        StmtKind::Pass => {}
        StmtKind::Break => { if ctx.loop_depth == 0 { ctx.span_error(stmt.span, "TY204", "'break' outside loop"); } else { let snap = crate::analysis::flow::save_flow(ctx); if let Some(frame) = ctx.loop_frames.last_mut() { frame.break_flows.push(snap); } } }
        StmtKind::Continue => if ctx.loop_depth == 0 { ctx.span_error(stmt.span, "TY204", "'continue' outside loop"); } else if let Some(frame) = ctx.loop_frames.last_mut() { frame.continue_unassigned.extend(ctx.flow.unassigned.iter().cloned()); },
    }
}

fn class_derives_base_exc(cls: &ClassType, env: &TypeEnv) -> bool
{
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(cls, env) { return vars.iter().all(|v| class_derives_base_exc(v, env)); }
    if cls.name == "BaseException" || cls.name == "Exception" || EXCEPTION_NAMES.contains(&cls.name.as_str()) { return true; }
    for node in crate::types::mro::c3_mro_nodes(&TType::Class(cls.clone()), env, false)
    {
        if let TType::Class(bc) = node
        {
            if bc.name == "BaseException" || bc.name == "Exception" || EXCEPTION_NAMES.contains(&bc.name.as_str()) { return true; }
            if bc.bases.iter().any(|bn| bn == "BaseException" || bn == "Exception" || EXCEPTION_NAMES.contains(&bn.as_str())) { return true; }
        }
    }
    cls.bases.iter().any(|bn| bn == "BaseException" || bn == "Exception" || EXCEPTION_NAMES.contains(&bn.as_str()))
}

pub(crate) fn derives_base_exception(ty: &TType, allow_none: bool, env: &TypeEnv) -> bool
{
    match resolve_type(ty, env)
    {
        TType::Never => true,
        TType::Primitive(Primitive::None) => allow_none,
        TType::Union(ms) => ms.iter().all(|m| derives_base_exception(m, allow_none, env)),
        TType::Type(inner) => derives_base_exception(&inner, false, env),
        TType::Class(cls) => class_derives_base_exc(&cls, env),
        _ => false,
    }
}

fn check_raise(exc: Option<&Expr>, cause: Option<&Expr>, ctx: &mut CheckContext)
{
    if let Some(e) = exc { let et = check_expr(e, ctx, None); if !derives_base_exception(&et, false, &ctx.type_env) { ctx.expr_error(e, "TY204", format!("Raised value must derive from BaseException, got '{}'", format_type(&et))); } }
    if let Some(c) = cause { let ct = check_expr(c, ctx, None); if !derives_base_exception(&ct, true, &ctx.type_env) { ctx.expr_error(c, "TY204", format!("Exception cause must derive from BaseException or None, got '{}'", format_type(&ct))); } }
}

fn check_assert(test: &Expr, msg: Option<&Expr>, ctx: &mut CheckContext)
{
    let tt = check_expr(test, ctx, None);
    check_truthy(&tt, test, ctx);
    let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, ctx);
    if let Some(m) = msg { let prev = ctx.flow.facts.clone(); ctx.flow.facts = combine_facts(&prev, &ef); check_expr(m, ctx, None); ctx.flow.facts = prev; }
    ctx.flow.facts = combine_facts(&ctx.flow.facts, &tf);
}
