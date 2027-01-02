//! Statement-level Python code emitter for Tython ASTs.

use std::collections::{BTreeMap, BTreeSet};

use crate::codegen::_ctrl_emit::{emit_class, emit_func, emit_if, emit_match, emit_try};
use crate::codegen::emit_common::{emit_interface_specs, emit_type_alias_specs, format_import_stmt};
use crate::codegen::expr_emit::emit_expr;
use crate::codegen::type_emit::TypeEmitContext;
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};

pub(super) struct StmtEmitter<'a, 'b>
{
    pub ctx: &'a mut TypeEmitContext<'b>,
    pub used_runtime: bool,
    pub module_globals: BTreeSet<String>,
    pub enclosing_locals: BTreeSet<String>,
    pub boundary_thunks: BTreeMap<String, String>,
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
            StmtKind::TypeAlias { name, type_params, type_param_specs, value, .. } =>
            {
                emit_type_alias_specs(name, type_params, type_param_specs, value, self.ctx)
                    .into_iter().map(|ln| format!("{indent}{ln}")).collect()
            }
            StmtKind::InterfaceDef { name, type_params, type_param_specs, fields, methods, .. } =>
            {
                emit_interface_specs(name, type_params, type_param_specs, fields, methods, self.ctx)
                    .into_iter().map(|ln| format!("{indent}{ln}")).collect()
            }
            StmtKind::VarDecl { kind, name, type_ann, value, .. } =>
            {
                let ann = self.ctx.format_var_annotation(stmt.id, *kind, type_ann.as_ref());
                match value { Some(v) => vec![format!("{indent}{name}: {ann} = {}", emit_expr(v))], None => vec![format!("{indent}{name}: {ann}")] }
            }
            StmtKind::VarUnpack { target, value, .. } => vec![format!("{indent}{} = {}", emit_expr(target), emit_expr(value))],
            StmtKind::AnnAssign { target, type_ann, value } =>
            {
                let ann = self.ctx.emit_type_node(type_ann);
                match value { Some(v) => vec![format!("{indent}{}: {ann} = {}", emit_expr(target), emit_expr(v))], None => vec![format!("{indent}{}: {ann}", emit_expr(target))] }
            }
            StmtKind::Assign { target, value, op } =>
            {
                let op_str = op.as_deref().unwrap_or("=");
                vec![format!("{indent}{} {op_str} {}", emit_expr(target), emit_expr(value))]
            }
            StmtKind::AssignChain { targets, value } =>
            {
                let mut parts: Vec<String> = targets.iter().map(emit_expr).collect();
                parts.push(emit_expr(value));
                vec![format!("{indent}{}", parts.join(" = "))]
            }
            StmtKind::Return { value } => match value
            {
                Some(v) => vec![format!("{indent}return {}", emit_expr(v))],
                None => vec![format!("{indent}return")],
            },
            StmtKind::Raise { exc, cause } => match (exc, cause)
            {
                (Some(e), Some(c)) => vec![format!("{indent}raise {} from {}", emit_expr(e), emit_expr(c))],
                (Some(e), None) => vec![format!("{indent}raise {}", emit_expr(e))],
                (None, _) => vec![format!("{indent}raise")],
            },
            StmtKind::Assert { test, msg } => match msg
            {
                Some(m) => vec![format!("{indent}assert {}, {}", emit_expr(test), emit_expr(m))],
                None => vec![format!("{indent}assert {}", emit_expr(test))],
            },
            StmtKind::Del { targets } =>
            {
                let ts: Vec<String> = targets.iter().map(emit_expr).collect();
                vec![format!("{indent}del {}", ts.join(", "))]
            }
            StmtKind::Global(names) => vec![format!("{indent}global {}", names.join(", "))],
            StmtKind::Nonlocal(names) => vec![format!("{indent}nonlocal {}", names.join(", "))],
            StmtKind::With { items, body, is_async } =>
            {
                let kw = if *is_async { "async with" } else { "with" };
                let parts: Vec<String> = items.iter().map(|it| match &it.target
                {
                    Some(t) => format!("{} as {}", emit_expr(&it.context), emit_expr(t)),
                    None => emit_expr(&it.context),
                }).collect();
                let mut lines = vec![format!("{indent}{kw} {}:", parts.join(", "))];
                lines.extend(self.emit_block(body, &format!("{indent}    "), class_tp));
                lines
            }
            StmtKind::ExprStmt(e) => match &e.kind
            {
                ExprKind::Yield(Some(v)) => vec![format!("{indent}yield {}", emit_expr(v))],
                ExprKind::Yield(None) => vec![format!("{indent}yield")],
                ExprKind::YieldFrom(v) => vec![format!("{indent}yield from {}", emit_expr(v))],
                _ => vec![format!("{indent}{}", emit_expr(e))],
            },
            StmtKind::Pass => vec![format!("{indent}pass")],
            StmtKind::Break => vec![format!("{indent}break")],
            StmtKind::Continue => vec![format!("{indent}continue")],
            StmtKind::If { test, body, orelse } => emit_if(self, test, body, orelse, indent, class_tp),
            StmtKind::While { test, body, orelse } =>
            {
                let sub = format!("{indent}    ");
                let mut lines = vec![format!("{indent}while {}:", emit_expr(test))];
                lines.extend(self.emit_block(body, &sub, class_tp));
                if !orelse.is_empty()
                {
                    lines.push(format!("{indent}else:"));
                    lines.extend(self.emit_block(orelse, &sub, class_tp));
                }
                lines
            }
            StmtKind::For { target, iter_expr, body, orelse, is_async } =>
            {
                let kw = if *is_async { "async for" } else { "for" };
                let sub = format!("{indent}    ");
                let mut lines = vec![format!("{indent}{kw} {} in {}:", emit_expr(target), emit_expr(iter_expr))];
                lines.extend(self.emit_block(body, &sub, class_tp));
                if !orelse.is_empty()
                {
                    lines.push(format!("{indent}else:"));
                    lines.extend(self.emit_block(orelse, &sub, class_tp));
                }
                lines
            }
            StmtKind::Try { body, handlers, orelse, finalbody } =>
            {
                emit_try(self, body, handlers, orelse, finalbody, indent, class_tp)
            }
            StmtKind::Match { subject, cases } => emit_match(self, subject, cases, indent, class_tp),
            StmtKind::FuncDef { .. } => emit_func(self, stmt, indent, in_class, class_tp),
            StmtKind::ClassDef { .. } => emit_class(self, stmt, indent),
        }
    }
}

pub(super) fn is_docstring_stmt(stmt: &Stmt) -> bool
{
    matches!(&stmt.kind, StmtKind::ExprStmt(e) if matches!(&e.kind, ExprKind::Str(_) | ExprKind::RawPyStr(_)))
}
