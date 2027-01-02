//! Python stub (`.pyi`) code generator for Tython.

use crate::analysis::checker::CheckResult;
use crate::codegen::_import_filter::filter_used_imports;
use crate::codegen::_stmt_emit::is_docstring_stmt;
use crate::codegen::boundary::strip_boundary_decorators;
use crate::codegen::emit_common::{
    assemble_import_header, emit_interface_specs, emit_type_alias_specs, format_decorator,
    format_func_header_specs, format_tp_bracket, split_leading_imports,
};
use crate::codegen::py_emit::GENERATED_HEADER;
use crate::codegen::type_emit::{emit_typed_dict_lines, TypeEmitContext};
use crate::syntax::ast::{Stmt, StmtKind};

/// Emit a clean PEP 484 / PEP 695 `.pyi` stub file from a `CheckResult`.
pub fn emit_pyi(result: &CheckResult) -> String
{
    let mut ctx = TypeEmitContext::new(&result.var_types, &result.type_env);
    ctx.is_stub = true;
    ctx.collect_module(&result.module);
    let after_doc = match result.module.body.first()
    {
        Some(s) if is_docstring_stmt(s) => &result.module.body[1..],
        _ => result.module.body.as_slice(),
    };
    let (leading_imports, rest_body) = split_leading_imports(after_doc);
    let ov_names = collect_overload_names(rest_body);
    let mut body_sections: Vec<Vec<String>> = Vec::new();
    for stmt in rest_body
    {
        if matches!(&stmt.kind, StmtKind::If { .. })
        {
            body_sections.extend(crate::codegen::_pyi_if::emit_stub_if(stmt, result, &mut ctx, ""));
            continue;
        }
        if is_overloaded_impl(stmt, &ov_names) { continue; }
        let sec = emit_stub_stmt(stmt, &mut ctx, "", false);
        if !sec.is_empty() { body_sections.push(sec); }
    }
    let shapes = ctx.shape_defs.clone();
    let shape_sections: Vec<Vec<String>> = shapes
        .iter()
        .map(|(name, fields)| emit_typed_dict_lines(name, &[], fields, &mut ctx))
        .collect();
    let used_text = shape_sections
        .iter()
        .chain(body_sections.iter())
        .map(|sec| sec.join("\n"))
        .collect::<Vec<_>>()
        .join("\n");
    let used_imports = filter_used_imports(leading_imports, &used_text);
    let header = assemble_import_header(&ctx, &used_imports, false, false);

    let mut parts: Vec<String> = Vec::new();
    if !header.is_empty() { parts.push(header.join("\n")); }
    for sec in &shape_sections { parts.push(sec.join("\n")); }
    for sec in &body_sections { parts.push(sec.join("\n")); }
    let mut out = String::from(GENERATED_HEADER);
    out.push('\n');
    if parts.is_empty() { return out; }
    out.push_str(&parts.join("\n\n"));
    out.push('\n');
    out
}

fn collect_overload_names(stmts: &[Stmt]) -> std::collections::BTreeSet<String>
{
    stmts.iter().filter_map(|s| match &s.kind
    {
        StmtKind::FuncDef { name, decorators, is_private: false, .. }
            if crate::analysis::decls::overload_bind::is_overload_dec(decorators) => Some(name.clone()),
        _ => None,
    }).collect()
}

fn is_overloaded_impl(stmt: &Stmt, ov_names: &std::collections::BTreeSet<String>) -> bool
{
    matches!(&stmt.kind, StmtKind::FuncDef { name, decorators, .. }
        if ov_names.contains(name) && !crate::analysis::decls::overload_bind::is_overload_dec(decorators))
}

fn is_stmt_private(stmt: &Stmt) -> bool
{
    match &stmt.kind
    {
        StmtKind::TypeAlias { is_private, .. }
        | StmtKind::InterfaceDef { is_private, .. }
        | StmtKind::FuncDef { is_private, .. }
        | StmtKind::ClassDef { is_private, .. }
        | StmtKind::VarDecl { is_private, .. } => *is_private,
        _ => false,
    }
}

fn emit_stub_stmt(stmt: &Stmt, ctx: &mut TypeEmitContext<'_>, indent: &str, in_class: bool) -> Vec<String>
{
    if is_stmt_private(stmt) { return Vec::new(); }
    match &stmt.kind
    {
        StmtKind::TypeAlias { name, type_params, type_param_specs, value, .. } =>
        {
            emit_type_alias_specs(name, type_params, type_param_specs, value, ctx)
                .into_iter().map(|ln| format!("{indent}{ln}")).collect()
        }
        StmtKind::InterfaceDef { name, type_params, type_param_specs, fields, methods, .. } =>
        {
            emit_interface_specs(name, type_params, type_param_specs, fields, methods, ctx)
                .into_iter().map(|ln| format!("{indent}{ln}")).collect()
        }
        StmtKind::VarDecl { kind, name, type_ann, .. } =>
        {
            let ann = ctx.format_var_annotation(stmt.id, *kind, type_ann.as_ref());
            vec![format!("{indent}{name}: {ann}")]
        }
        StmtKind::VarUnpack { kind, target, is_private, .. } if !*is_private =>
        {
            let mut out = Vec::new();
            emit_unpack_stub(target, *kind, indent, ctx, &mut out);
            out
        }
        StmtKind::FuncDef { .. } => emit_stub_func(stmt, ctx, indent, in_class),
        StmtKind::ClassDef { .. } => emit_stub_class(stmt, ctx, indent),
        _ => Vec::new(),
    }
}

fn emit_unpack_stub(tgt: &crate::syntax::ast::Expr, kind: crate::syntax::ast::VarKind, indent: &str, ctx: &mut TypeEmitContext<'_>, out: &mut Vec<String>)
{
    match &tgt.kind
    {
        crate::syntax::ast::ExprKind::Name(n) => { let ann = ctx.format_var_annotation(tgt.id, kind, None); out.push(format!("{indent}{n}: {ann}")); }
        crate::syntax::ast::ExprKind::Tuple(es) | crate::syntax::ast::ExprKind::List(es) => for e in es { emit_unpack_stub(e, kind, indent, ctx, out); },
        crate::syntax::ast::ExprKind::Starred(i) => emit_unpack_stub(i, kind, indent, ctx, out),
        _ => {}
    }
}

fn emit_stub_func(stmt: &Stmt, ctx: &mut TypeEmitContext<'_>, indent: &str, in_class: bool) -> Vec<String>
{
    let StmtKind::FuncDef { name, type_params, type_param_specs, params, ret, decorators, is_async, .. } = &stmt.kind
    else { return Vec::new(); };
    let (_, kept_decs) = strip_boundary_decorators(decorators);
    let mut lines: Vec<String> = kept_decs.iter()
        .map(|d| format!("{indent}@{}", format_decorator(d, ctx))).collect();
    let hdr = format_func_header_specs(
        name, type_params, type_param_specs, params, ret.as_ref(), ctx, indent, *is_async, in_class, true,
    );
    lines.push(format!("{hdr} ..."));
    lines
}

fn emit_stub_class(stmt: &Stmt, ctx: &mut TypeEmitContext<'_>, indent: &str) -> Vec<String>
{
    let StmtKind::ClassDef { name, type_params, type_param_specs, bases, keywords, fields, body, decorators, .. } = &stmt.kind else { return Vec::new(); };
    let mut lines: Vec<String> = decorators.iter().map(|d| format!("{indent}@{}", format_decorator(d, ctx))).collect();
    let tp = format_tp_bracket(type_params, type_param_specs, ctx);
    let mut bp: Vec<String> = bases.iter().map(crate::codegen::expr_emit::emit_expr).collect();
    for (kw, v) in keywords { bp.push(match kw { Some(k) => format!("{k}={}", crate::codegen::expr_emit::emit_expr(v)), None => format!("**{}", crate::codegen::expr_emit::emit_expr(v)) }); }
    let bs = if bp.is_empty() { String::new() } else { format!("({})", bp.join(", ")) };
    lines.push(format!("{indent}class {name}{tp}{bs}:"));
    let body_indent = format!("{indent}    ");
    let mut inner: Vec<String> = Vec::new();
    for s in body { if matches!(&s.kind, StmtKind::ClassDef { is_private: false, .. }) { inner.extend(emit_stub_class(s, ctx, &body_indent)); } }
    for s in body
    {
        if let StmtKind::VarDecl { kind, name: vn, type_ann, is_private: false, .. } = &s.kind
        {
            let ann = ctx.format_var_annotation(s.id, *kind, type_ann.as_ref());
            inner.push(format!("{body_indent}{vn}: {ann}"));
        }
    }
    for fld in fields
    {
        if fld.optional && !fld.is_private
        {
            let t_str = ctx.emit_type_node(&fld.type_ann);
            inner.push(format!("{body_indent}{}: {t_str} | None", fld.name));
        }
    }
    let m_ov = collect_overload_names(body);
    for s in body
    {
        if matches!(&s.kind, StmtKind::FuncDef { is_private: false, .. }) && !is_overloaded_impl(s, &m_ov)
        {
            inner.extend(emit_stub_func(s, ctx, &body_indent, true));
        }
    }
    if inner.is_empty()
    {
        if let Some(last) = lines.last_mut() { last.push_str(" ..."); }
    }
    else { lines.extend(inner); }
    lines
}
