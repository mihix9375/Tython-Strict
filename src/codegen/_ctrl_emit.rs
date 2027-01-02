//! Control-flow and declaration statement emission helpers for Python output.

use crate::codegen::_global_scan::analyze_func_scope;
use crate::codegen::_stmt_emit::{is_docstring_stmt, StmtEmitter};
use crate::codegen::boundary::{emit_boundary_checks_with_thunks, strip_boundary_decorators};
use crate::codegen::emit_common::{format_decorator, format_func_header_specs, format_tp_bracket};
use crate::codegen::_pat_emit::emit_case_pattern;
use crate::codegen::expr_emit::emit_expr;
use crate::syntax::ast::{Expr, MatchCase, Stmt, StmtKind, TryHandler};

pub(super) fn emit_if(em: &mut StmtEmitter<'_, '_>, test: &Expr, body: &[Stmt], orelse: &[Stmt], indent: &str, class_tp: &[String]) -> Vec<String>
{
    let sub_indent = format!("{indent}    ");
    let mut lines = vec![format!("{indent}if {}:", emit_expr(test))];
    lines.extend(em.emit_block(body, &sub_indent, class_tp));
    let mut cur = orelse;
    while cur.len() == 1
    {
        if let StmtKind::If { test: st, body: sb, orelse: so } = &cur[0].kind
        {
            lines.push(format!("{indent}elif {}:", emit_expr(st)));
            lines.extend(em.emit_block(sb, &sub_indent, class_tp));
            cur = so;
            continue;
        }
        break;
    }
    if !cur.is_empty()
    {
        lines.push(format!("{indent}else:"));
        lines.extend(em.emit_block(cur, &sub_indent, class_tp));
    }
    lines
}

pub(super) fn emit_try(em: &mut StmtEmitter<'_, '_>, body: &[Stmt], handlers: &[TryHandler], orelse: &[Stmt], finalbody: &[Stmt], indent: &str, class_tp: &[String]) -> Vec<String>
{
    let sub_indent = format!("{indent}    ");
    let mut lines = vec![format!("{indent}try:")];
    lines.extend(em.emit_block(body, &sub_indent, class_tp));
    for h in handlers
    {
        let pfx = if h.is_star { "except*" } else { "except" };
        let hdr = match (&h.exc_type, &h.name)
        {
            (Some(exc), Some(nm)) => format!("{indent}{pfx} {} as {nm}:", emit_expr(exc)),
            (Some(exc), None) => format!("{indent}{pfx} {}:", emit_expr(exc)),
            (None, _) => format!("{indent}except:"),
        };
        lines.push(hdr);
        lines.extend(em.emit_block(&h.body, &sub_indent, class_tp));
    }
    if !orelse.is_empty()
    {
        lines.push(format!("{indent}else:"));
        lines.extend(em.emit_block(orelse, &sub_indent, class_tp));
    }
    if !finalbody.is_empty()
    {
        lines.push(format!("{indent}finally:"));
        lines.extend(em.emit_block(finalbody, &sub_indent, class_tp));
    }
    lines
}

pub(super) fn emit_match(em: &mut StmtEmitter<'_, '_>, subject: &Expr, cases: &[MatchCase], indent: &str, class_tp: &[String]) -> Vec<String>
{
    let mut lines = vec![format!("{indent}match {}:", emit_expr(subject))];
    let (c_indent, b_indent) = (format!("{indent}    "), format!("{indent}        "));
    let mut tmp_idx = 0usize;
    for c in cases
    {
        let (pat_str, extra_guard) = emit_case_pattern(&c.pattern, &mut tmp_idx);
        let guard = match (extra_guard, c.guard.as_ref().map(emit_expr))
        {
            (Some(eg), Some(ug)) => format!(" if {eg} and ({ug})"),
            (Some(eg), None) => format!(" if {eg}"),
            (None, Some(ug)) => format!(" if {ug}"),
            (None, None) => String::new(),
        };
        lines.push(format!("{c_indent}case {pat_str}{guard}:"));
        lines.extend(em.emit_block(&c.body, &b_indent, class_tp));
    }
    lines
}

pub(super) fn emit_func(em: &mut StmtEmitter<'_, '_>, stmt: &Stmt, indent: &str, in_class: bool, class_tp: &[String]) -> Vec<String>
{
    let StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, body, decorators, is_async, .. } = &stmt.kind
    else { return Vec::new(); };
    let (has_boundary, kept_decs) = strip_boundary_decorators(decorators);
    let mut lines: Vec<String> = kept_decs.iter().map(|d| format!("{indent}@{}", emit_expr(d))).collect();
    lines.push(format_func_header_specs(
        name, type_params, type_param_specs, params, ret.as_ref(), em.ctx, indent, *is_async, in_class, false,
    ));
    let hdr_len = lines.len();
    let body_indent = format!("{indent}    ");
    let scope_info = analyze_func_scope(params, body, &em.module_globals, &em.enclosing_locals);
    let mut scope_decls = Vec::new();
    if !scope_info.auto_globals.is_empty()
    {
        scope_decls.push(format!("{body_indent}global {}", scope_info.auto_globals.join(", ")));
    }
    if !scope_info.auto_nonlocals.is_empty()
    {
        scope_decls.push(format!("{body_indent}nonlocal {}", scope_info.auto_nonlocals.join(", ")));
    }
    let checks = if has_boundary
    {
        let c = emit_boundary_checks_with_thunks(
            name, type_params, params, em.ctx.type_env, &body_indent, class_tp, &mut em.boundary_thunks,
        );
        if !c.is_empty() { em.used_runtime = true; }
        c
    }
    else { Vec::new() };
    let mut rest = body.as_slice();
    if (!checks.is_empty() || !scope_decls.is_empty()) && !rest.is_empty() && is_docstring_stmt(&rest[0])
    {
        lines.extend(em.emit_stmt(&rest[0], &body_indent, false, class_tp));
        rest = &rest[1..];
    }
    lines.extend(scope_decls);
    lines.extend(checks);
    let prev_enclosing = std::mem::replace(&mut em.enclosing_locals, scope_info.child_enclosing);
    let prev_tp = em.ctx.active_type_params.len(); em.ctx.active_type_params.extend(type_params.iter().cloned());
    if !rest.is_empty() { lines.extend(em.emit_block(rest, &body_indent, class_tp)); }
    else if lines.len() == hdr_len { lines.push(format!("{body_indent}pass")); }
    em.ctx.active_type_params.truncate(prev_tp);
    em.enclosing_locals = prev_enclosing;
    lines
}

pub(super) fn emit_class(em: &mut StmtEmitter<'_, '_>, stmt: &Stmt, indent: &str) -> Vec<String>
{
    let StmtKind::ClassDef { name, type_params, type_param_specs, bases, keywords, fields, body, decorators, .. } = &stmt.kind else { return Vec::new(); };
    let mut lines: Vec<String> = decorators.iter().map(|d| format!("{indent}@{}", format_decorator(d, em.ctx))).collect();
    let tp = format_tp_bracket(type_params, type_param_specs, em.ctx);
    let mut bparts: Vec<String> = bases.iter().map(emit_expr).collect();
    for (kw, v) in keywords { bparts.push(match kw { Some(k) => format!("{k}={}", emit_expr(v)), None => format!("**{}", emit_expr(v)) }); }
    let bs = if bparts.is_empty() { String::new() } else { format!("({})", bparts.join(", ")) };
    lines.push(format!("{indent}class {name}{tp}{bs}:"));
    let body_indent = format!("{indent}    ");
    let mut emitted = Vec::new();
    let mut rest = body.as_slice();
    if !rest.is_empty() && is_docstring_stmt(&rest[0])
    {
        emitted.extend(em.emit_stmt(&rest[0], &body_indent, false, &[]));
        rest = &rest[1..];
    }
    let prev_tp = em.ctx.active_type_params.len(); em.ctx.active_type_params.extend(type_params.iter().cloned());
    let opt_fields: Vec<_> = fields.iter().filter(|f| f.optional).collect();
    let is_enum = bases.iter().any(|b| crate::analysis::modules::pyi::types::expr_chain(b).is_some_and(|c| crate::analysis::decls::enum_synth::enum_kind_of_name(&c).is_some()));
    for s in rest.iter().filter(|s| !matches!(&s.kind, StmtKind::FuncDef { .. }))
    {
        if !opt_fields.is_empty() && matches!(&s.kind, StmtKind::Pass) { continue; }
        if is_enum { if let StmtKind::VarDecl { name: vn, type_ann, value: Some(v), .. } = &s.kind { let lhs = match type_ann { Some(a) => format!("{vn}: {}", em.ctx.emit_type_node(a)), None => vn.clone() }; emitted.push(format!("{body_indent}{lhs} = {}", emit_expr(v))); continue; } }
        emitted.extend(em.emit_stmt(s, &body_indent, true, type_params));
    }
    for fld in opt_fields
    {
        let t_str = em.ctx.emit_type_node(&fld.type_ann);
        emitted.push(format!("{body_indent}{}: {t_str} | None = None", fld.name));
    }
    for m in rest.iter().filter(|s| matches!(&s.kind, StmtKind::FuncDef { .. }))
    {
        if !emitted.is_empty() { emitted.push(String::new()); }
        emitted.extend(em.emit_stmt(m, &body_indent, true, type_params));
    }
    em.ctx.active_type_params.truncate(prev_tp);
    if emitted.is_empty() { lines.push(format!("{body_indent}pass")); } else { lines.extend(emitted); }
    lines
}
