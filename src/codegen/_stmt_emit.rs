//! Statement-level Python code emitter for Tython ASTs.

use crate::codegen::_ctrl_emit::{emit_class, emit_func, emit_if, emit_match, emit_try};
use crate::codegen::emit_common::{emit_interface, emit_type_alias, format_import_stmt};
use crate::codegen::expr_emit::emit_expr;
use crate::codegen::type_emit::TypeEmitContext;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};

pub(super) struct StmtEmitter<'a, 'b>
{
    pub ctx: &'a mut TypeEmitContext<'b>,
    pub used_runtime: bool,
}

impl StmtEmitter<'_, '_>
{
    pub(super) fn emit_block(&mut self, stmts: &[Stmt], indent: &str, class_tp: &[String]) -> Vec<String>
    {
        let mut lines = Vec::new();
        for (idx, stmt) in stmts.iter().enumerate()
        {
            if indent.is_empty()
                && idx > 0
                && matches!(
                    &stmt.kind,
                    StmtKind::ClassDef { .. } | StmtKind::FuncDef { .. } | StmtKind::InterfaceDef { .. }
                )
            {
                lines.push(String::new());
                lines.push(String::new());
            }
            else if !indent.is_empty() && idx > 0 && matches!(&stmt.kind, StmtKind::FuncDef { .. })
            {
                lines.push(String::new());
            }
            lines.extend(self.emit_stmt(stmt, indent, false, class_tp));
        }
        lines
    }

    pub(super) fn emit_stmt(&mut self, stmt: &Stmt, indent: &str, in_class: bool, class_tp: &[String]) -> Vec<String>
    {
        match &stmt.kind
        {
            StmtKind::Import { .. } | StmtKind::ImportFrom { .. } =>
            {
                vec![format!("{indent}{}", format_import_stmt(stmt))]
            }
            StmtKind::TypeAlias { name, type_params, value, .. } =>
            {
                emit_type_alias(name, type_params, value, self.ctx)
                    .into_iter().map(|ln| format!("{indent}{ln}")).collect()
            }
            StmtKind::InterfaceDef { name, type_params, fields, methods, .. } =>
            {
                emit_interface(name, type_params, fields, methods, self.ctx)
                    .into_iter().map(|ln| format!("{indent}{ln}")).collect()
            }
            StmtKind::VarDecl { kind, name, type_ann, value, .. } =>
            {
                let ann = self.ctx.format_var_annotation(stmt.id, *kind, type_ann.as_ref());
                match value
                {
                    Some(v) => vec![format!("{indent}{name}: {ann} = {}", emit_expr(v))],
                    None => vec![format!("{indent}{name}: {ann}")],
                }
            }
            StmtKind::Assign { target, value, op } =>
            {
                let op_str = op.as_deref().unwrap_or("=");
                vec![format!("{indent}{} {op_str} {}", emit_expr(target), emit_expr(value))]
            }
            StmtKind::Return { value } => match value
            {
                Some(v) => vec![format!("{indent}return {}", emit_expr(v))],
                None => vec![format!("{indent}return")],
            },
            StmtKind::Raise { exc } => match exc
            {
                Some(e) => vec![format!("{indent}raise {}", emit_expr(e))],
                None => vec![format!("{indent}raise")],
            },
            StmtKind::ExprStmt(e) => vec![format!("{indent}{}", emit_expr(e))],
            StmtKind::Pass => vec![format!("{indent}pass")],
            StmtKind::Break => vec![format!("{indent}break")],
            StmtKind::Continue => vec![format!("{indent}continue")],
            StmtKind::If { test, body, orelse } => emit_if(self, test, body, orelse, indent, class_tp),
            StmtKind::While { test, body } =>
            {
                let mut lines = vec![format!("{indent}while {}:", emit_expr(test))];
                lines.extend(self.emit_block(body, &format!("{indent}    "), class_tp));
                lines
            }
            StmtKind::For { target, iter_expr, body } =>
            {
                let mut lines = vec![format!("{indent}for {} in {}:", emit_expr(target), emit_expr(iter_expr))];
                lines.extend(self.emit_block(body, &format!("{indent}    "), class_tp));
                lines
            }
            StmtKind::Try { body, handlers, finalbody } => emit_try(self, body, handlers, finalbody, indent, class_tp),
            StmtKind::Match { subject, cases } => emit_match(self, subject, cases, indent, class_tp),
            StmtKind::FuncDef { .. } => emit_func(self, stmt, indent, in_class, class_tp),
            StmtKind::ClassDef { .. } => emit_class(self, stmt, indent),
        }
    }
}

pub(super) fn is_docstring_stmt(stmt: &Stmt) -> bool
{
    matches!(&stmt.kind, StmtKind::ExprStmt(e) if matches!(&e.kind, ExprKind::Str(_)))
}
