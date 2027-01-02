//! Helpers for `except*` validation (`#297`) and `with` suppression detection (`#293`, `#299`).

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::ops::flatten_members;
use crate::analysis::type_subst::collect_class_members;
use crate::syntax::ast::{Stmt, StmtKind};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{LiteralVal, Primitive, TType};

/// Return `true` if `ctx_t`'s `__exit__`/`__aexit__` may return a truthy value and suppress exceptions.
pub(super) fn cm_can_suppress(ctx_t: &TType, is_async: bool, env: &TypeEnv) -> bool
{
    let exit_m = if is_async { "__aexit__" } else { "__exit__" };
    let res = resolve_type(ctx_t, env);
    for m in flatten_members(&res)
    {
        match &m
        {
            TType::Class(_) | TType::Interface(_) =>
            {
                let (_, methods) = collect_class_members(&m, env);
                let Some(em) = methods.get(exit_m) else { return true; };
                let mut ret = resolve_type(&em.ret, env);
                if is_async { if let TType::Awaitable(i) = ret { ret = resolve_type(&i, env); } }
                if !ret_never_suppresses(&ret, env) { return true; }
            }
            TType::Never => {}
            _ => return true,
        }
    }
    false
}

fn ret_never_suppresses(ret: &TType, env: &TypeEnv) -> bool
{
    let res = resolve_type(ret, env);
    flatten_members(&res).iter().all(|m| matches!(
        resolve_type(m, env),
        TType::Primitive(Primitive::None) | TType::Literal(LiteralVal::Bool(false)) | TType::Never
    ))
}

/// Return `true` if any member of `ty` is or derives from `BaseExceptionGroup` / `ExceptionGroup`.
pub(super) fn is_exc_group_type(ty: &TType, env: &TypeEnv) -> bool
{
    let res = resolve_type(ty, env);
    match res
    {
        TType::Union(ms) => ms.iter().any(|m| is_exc_group_type(m, env)),
        TType::Type(i) => is_exc_group_type(&i, env),
        TType::Class(c) =>
        {
            if matches!(c.name.as_str(), "ExceptionGroup" | "BaseExceptionGroup") { return true; }
            crate::types::mro::c3_mro_nodes(&TType::Class(c), env, false).into_iter()
                .any(|n| matches!(n, TType::Class(bc) if matches!(bc.name.as_str(), "ExceptionGroup" | "BaseExceptionGroup")))
        }
        _ => false,
    }
}

/// Forbid `return` (outside nested def/class) and `break`/`continue` (outside nested loop/def/class) in `except*`.
pub(super) fn check_except_star_body(stmts: &[Stmt], ctx: &mut CheckContext)
{
    let mut stack: Vec<(&Stmt, bool)> = stmts.iter().map(|s| (s, false)).collect();
    while let Some((s, in_loop)) = stack.pop()
    {
        match &s.kind
        {
            StmtKind::FuncDef { .. } | StmtKind::ClassDef { .. } => {}
            StmtKind::Return { .. } => ctx.span_error(s.span, "TY204", "'return' cannot appear in an 'except*' block"),
            StmtKind::Break if !in_loop => ctx.span_error(s.span, "TY204", "'break' cannot appear in an 'except*' block"),
            StmtKind::Continue if !in_loop => ctx.span_error(s.span, "TY204", "'continue' cannot appear in an 'except*' block"),
            StmtKind::For { body, orelse, .. } | StmtKind::While { body, orelse, .. } =>
            {
                for b in body { stack.push((b, true)); }
                for o in orelse { stack.push((o, in_loop)); }
            }
            _ => crate::analysis::ast_walk::for_each_stmt_block(s, false, &mut |blk| { for x in blk { stack.push((x, in_loop)); } }),
        }
    }
}
