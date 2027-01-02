//! Statement checking dispatch, assignments, control flow, hoisting, and `try`/`with`.

pub(crate) mod assign;
pub(crate) mod assign_sub;
pub(crate) mod assign_union;
pub(crate) mod ctrl;
pub(crate) mod ctrl_hoist;
pub(crate) mod try_with;
pub(crate) mod var_unpack;

use std::collections::BTreeSet;

use crate::analysis::binder::{bind_import, bind_resolve_func_type};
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
use crate::syntax::ast::{Expr, Stmt, StmtKind};
use crate::types::format::{format_type, format_type_pair};
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, Primitive, TType};

/// Check a sequence of statements, propagating early-exit narrowing facts.
pub fn check_block(stmts: &[Stmt], ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    for stmt in stmts { check_stmt(stmt, ctx, loader); }
}

/// Check a single Tython statement and update `ctx`.
pub fn check_stmt(stmt: &Stmt, ctx: &mut CheckContext, loader: &mut ModuleLoader)
{
    match &stmt.kind
    {
        StmtKind::VarDecl { .. } => check_var_decl(stmt, ctx),
        StmtKind::VarUnpack { .. } => crate::analysis::stmt::var_unpack::check_var_unpack(stmt, ctx),
        StmtKind::AnnAssign { .. } => crate::analysis::stmt::var_unpack::check_ann_assign(stmt, ctx),
        StmtKind::Assign { .. } => check_assign(stmt, ctx),
        StmtKind::AssignChain { targets, value } => check_assign_chain(targets, value, stmt.span, ctx),
        StmtKind::Return { value } => check_return(value.as_ref(), stmt, ctx),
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
        StmtKind::FuncDef { name, type_params, params, ret, body, is_async, is_private, .. } =>
        {
            if ctx.scopes.lookup_local(ctx.scope, name).is_none()
            {
                let empty_tp = BTreeSet::new();
                let mut ignored = Vec::new();
                let mut fn_t = bind_resolve_func_type(name, type_params, params, ret.as_ref(), &ctx.type_env, &mut ignored, &ctx.filename, None, &empty_tp);
                fn_t.is_async = *is_async;
                fn_t.orderable_tps = infer_orderable_tps(params, body, type_params);
                ctx.scopes.define(ctx.scope, Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private));
            }
            if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
            check_func_header(stmt, ctx, None, &[]);
            check_func_body(stmt, ctx, loader, None, &[]);
        }
        StmtKind::ClassDef { name, type_params, bases, fields, methods, body, decorators, is_private, .. } =>
        {
            let mut need_bases = true;
            if ctx.scopes.lookup_local(ctx.scope, name).is_none()
            {
                let def_id = make_class_def_id(&ctx.filename, stmt.span, name);
                check_class_bases(name, &def_id, bases, type_params, ctx);
                need_bases = false;
                let mut cls_t = resolve_class_full(name, type_params, bases, fields, methods, body, decorators, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, stmt.span, Some(&ctx.dc_aliases));
                let has_dc = decorators.iter().any(|d| is_dc_dec(d, &ctx.dc_aliases));
                let has_init = methods.iter().any(|m| matches!(&m.kind, StmtKind::FuncDef { name: mn, .. } if mn == "__init__"));
                synthesize_dataclass(stmt, &mut cls_t, has_dc, has_init, ctx);
                let ct = TType::Class(cls_t);
                ctx.type_env.insert(def_id, ct.clone()); ctx.type_env.insert(name.clone(), ct.clone());
                ctx.scopes.define(ctx.scope, Symbol::new(name, TType::Type(Box::new(ct)), SymbolKind::Class, stmt.span.line, stmt.span.col, *is_private));
            }
            if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
            check_class_header_with_bases(stmt, ctx, need_bases); check_class_body_immediate(stmt, ctx, loader); check_class_body(stmt, ctx, loader);
        }
        StmtKind::InterfaceDef { name, .. } => { if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); } check_interface_def(stmt, ctx); }
        StmtKind::TypeAlias { name, type_params, value, is_private } =>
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
        StmtKind::Import { names } =>
        {
            bind_import(stmt, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename, loader);
            if !ctx.in_func { for (n, al) in names { if n != "*" { ctx.runtime_defined.insert(al.clone().unwrap_or_else(|| n.split('.').next().unwrap_or(n).to_string())); } } }
        }
        StmtKind::ImportFrom { names, .. } =>
        {
            bind_import(stmt, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename, loader);
            if !ctx.in_func { for (n, al) in names { if n != "*" { ctx.runtime_defined.insert(al.clone().unwrap_or_else(|| n.clone())); } } }
        }
        StmtKind::Pass => {}
        StmtKind::Break => { if ctx.loop_depth == 0 { ctx.span_error(stmt.span, "TY204", "'break' outside loop"); } else { let snap = crate::analysis::flow::save_flow(ctx); if let Some(frame) = ctx.loop_frames.last_mut() { frame.break_flows.push(snap); } } }
        StmtKind::Continue => if ctx.loop_depth == 0 { ctx.span_error(stmt.span, "TY204", "'continue' outside loop"); } else if let Some(frame) = ctx.loop_frames.last_mut() { frame.continue_unassigned.extend(ctx.flow.unassigned.iter().cloned()); },
    }
}

fn check_return(value: Option<&Expr>, stmt: &Stmt, ctx: &mut CheckContext)
{
    let Some(ret) = ctx.ret_type.clone() else { ctx.span_error(stmt.span, "TY204", "'return' outside function"); return; };
    let ret_res = resolve_type(&ret, &ctx.type_env);
    let Some(val_expr) = value else { if !matches!(ret_res, TType::Primitive(Primitive::None) | TType::Unknown | TType::Error) { ctx.span_error(stmt.span, "TY204", format!("Missing return value; expected '{}'", format_type(&ret))); } return; };
    let val_t = check_expr(val_expr, ctx, Some(&ret));
    if matches!(ret_res, TType::Primitive(Primitive::None)) { if !matches!(resolve_type(&val_t, &ctx.type_env), TType::Primitive(Primitive::None) | TType::Never | TType::Error) { ctx.expr_error(val_expr, "TY204", "Function returning None cannot return a value"); } return; }
    if !is_assignable(&val_t, &ret, &ctx.type_env) { let (sa, sb) = format_type_pair(&val_t, &ret, &ctx.type_env, &ctx.filename); crate::analysis::expr::guard::report_type_mismatch(val_expr, &val_t, &ret, format!("Return type '{sa}' incompatible with '{sb}'"), ctx); }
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
    if let Some(e) = exc
    {
        let et = check_expr(e, ctx, None);
        if !derives_base_exception(&et, false, &ctx.type_env) { ctx.expr_error(e, "TY204", format!("Raised value must derive from BaseException, got '{}'", format_type(&et))); }
    }
    if let Some(c) = cause
    {
        let ct = check_expr(c, ctx, None);
        if !derives_base_exception(&ct, true, &ctx.type_env) { ctx.expr_error(c, "TY204", format!("Exception cause must derive from BaseException or None, got '{}'", format_type(&ct))); }
    }
}

fn check_assert(test: &Expr, msg: Option<&Expr>, ctx: &mut CheckContext)
{
    let tt = check_expr(test, ctx, None);
    check_truthy(&tt, test, ctx);
    let (tf, ef) = crate::analysis::narrowing::extract_narrowing_ctx(test, ctx);
    if let Some(m) = msg { let prev = ctx.flow.facts.clone(); ctx.flow.facts = combine_facts(&prev, &ef); check_expr(m, ctx, None); ctx.flow.facts = prev; }
    ctx.flow.facts = combine_facts(&ctx.flow.facts, &tf);
}
