//! Statement checking dispatch for Tython.

use std::collections::BTreeSet;

use crate::analysis::_assign_check::{check_assign, check_var_decl};
use crate::analysis::_ctrl_check::{check_for_stmt, check_if_stmt, check_try_stmt, check_while_stmt};
use crate::analysis::_decl_check::{check_class_def, check_func_def, check_interface_def};
use crate::analysis::binder::{bind_import, bind_resolve_func_type};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::match_check::check_match_stmt;
use crate::analysis::module_loader::ModuleLoader;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Stmt, StmtKind};
use crate::types::format::format_type;
use crate::types::subtyping::is_assignable;
use crate::types::typesys::{Primitive, TType};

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
        StmtKind::Assign { .. } => check_assign(stmt, ctx),
        StmtKind::Return { value } => check_return(value.as_ref(), stmt, ctx),
        StmtKind::Raise { exc } => if let Some(e) = exc { check_expr(e, ctx, None); },
        StmtKind::ExprStmt(expr) => { check_expr(expr, ctx, None); }
        StmtKind::If { .. } => check_if_stmt(stmt, ctx, loader),
        StmtKind::While { .. } => check_while_stmt(stmt, ctx, loader),
        StmtKind::For { .. } => check_for_stmt(stmt, ctx, loader),
        StmtKind::Try { .. } => check_try_stmt(stmt, ctx, loader),
        StmtKind::Match { .. } => check_match_stmt(stmt, ctx, loader),
        StmtKind::FuncDef { name, type_params, params, ret, is_private, .. } =>
        {
            if ctx.scopes.lookup_local(ctx.scope, name).is_none()
            {
                let empty_tp = BTreeSet::new();
                let mut ignored = Vec::new();
                let fn_t = bind_resolve_func_type(
                    name, type_params, params, ret.as_ref(), &ctx.type_env, &mut ignored,
                    &ctx.filename, None, &empty_tp,
                );
                ctx.scopes.define(
                    ctx.scope,
                    Symbol::new(name, TType::Func(fn_t), SymbolKind::Func, stmt.span.line, stmt.span.col, *is_private),
                );
            }
            check_func_def(stmt, ctx, loader, None, &[]);
        }
        StmtKind::ClassDef { .. } => check_class_def(stmt, ctx, loader),
        StmtKind::InterfaceDef { .. } => check_interface_def(stmt, ctx),
        StmtKind::TypeAlias { name, type_params, value, is_private } =>
        {
            if !ctx.type_env.contains_key(name)
            {
                let tp: BTreeSet<String> = type_params.iter().cloned().collect();
                let resolved = resolve_type_node(value, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &tp, Some(name));
                ctx.type_env.insert(name.clone(), resolved.clone());
                ctx.scopes.define(
                    ctx.scope,
                    Symbol::new(name, resolved, SymbolKind::TypeAlias, stmt.span.line, stmt.span.col, *is_private),
                );
            }
        }
        StmtKind::Import { .. } | StmtKind::ImportFrom { .. } =>
        {
            bind_import(stmt, &mut ctx.scopes, ctx.scope, &mut ctx.type_env, &mut ctx.diagnostics, &ctx.filename, loader);
        }
        StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
    }
}

fn check_return(value: Option<&crate::syntax::ast::Expr>, stmt: &Stmt, ctx: &mut CheckContext)
{
    let Some(ret) = ctx.ret_type.clone() else
    {
        ctx.span_error(stmt.span, "TY204", "'return' outside function");
        return;
    };
    let Some(val_expr) = value else
    {
        if !matches!(ret, TType::Primitive(Primitive::None) | TType::Unknown)
        {
            ctx.span_error(stmt.span, "TY204", format!("Missing return value; expected '{}'", format_type(&ret)));
        }
        return;
    };
    let val_t = check_expr(val_expr, ctx, Some(&ret));
    if matches!(ret, TType::Primitive(Primitive::None))
    {
        ctx.expr_error(val_expr, "TY204", "Function returning None cannot return a value");
        return;
    }
    if !is_assignable(&val_t, &ret, &ctx.type_env)
    {
        ctx.expr_error(
            val_expr, "TY204",
            format!("Return type '{}' incompatible with '{}'", format_type(&val_t), format_type(&ret)),
        );
    }
}
