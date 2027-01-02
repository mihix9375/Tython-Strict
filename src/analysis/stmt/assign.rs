//! Variable declaration, assignment, chained assignment, attribute, and `del` checking.

use std::collections::BTreeSet;

use crate::analysis::builtins::{lookup_builtin_value, resolve_attribute};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::attr::inspect_class_attr;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dunders::check_aug_dunder;
use crate::analysis::expr::guard::{check_sub_usable, report_type_mismatch, require_usable};
use crate::analysis::expr::ops::check_bin_op;
use crate::analysis::flow::narrow_assigned_type;
use crate::analysis::scope::checks::check_not_const_rebind;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::stmt::assign_sub::{assign_subscript_val, assign_unpack, aug_binop, check_assign_subscript, check_del_typed_dict};
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, SubscriptSlice, VarKind};
use crate::syntax::token::Span;
use crate::types::format::{format_type, format_type_pair};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{Primitive, TType};

/// Check a `const`/`let`/typed declaration and register it in `ctx.scopes`.
pub(crate) fn check_var_decl(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::VarDecl { kind, name, type_ann, value, is_private } = &stmt.kind else { return; };
    let empty_tp = BTreeSet::new();
    let final_ann = type_ann.as_ref().and_then(crate::analysis::decls::namedtuple::is_final_type_node);
    let ann_t = if final_ann == Some(true) { None } else { type_ann.as_ref().map(|a| resolve_type_node(a, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &empty_tp, None)) };
    let mut narrowed_t = None;
    let var_t = if let Some(val) = value { let vt = check_expr(val, ctx, ann_t.as_ref()); if let Some(ref ann) = ann_t { if !is_assignable(&vt, ann, &ctx.type_env) { let (sa, sb) = format_type_pair(&vt, ann, &ctx.type_env, &ctx.filename); report_type_mismatch(val, &vt, ann, format!("Cannot assign '{sa}' to '{sb}'"), ctx); } else { narrowed_t = narrow_assigned_type(ann, &vt, &ctx.type_env); } ann.clone() } else { vt } } else { ann_t.unwrap_or(TType::Unknown) };

    if !ctx.in_func && *kind == VarKind::Const { if let Some(Expr { kind: ExprKind::Str(s), .. }) = value { ctx.const_str_values.insert(name.clone(), s.clone()); } }
    let alias_src = if ctx.in_func { match value { Some(Expr { kind: ExprKind::Name(src), .. }) if ctx.closure_flow.knows_nested(ctx.resolve_fn_alias(src)) => Some(src.clone()), _ => None } } else { None };
    if !ctx.in_func { ctx.runtime_defined.insert(name.clone()); }
    ctx.var_types.insert(stmt.id, var_t.clone());
    let skind = if *kind == VarKind::Const || final_ann.is_some() { SymbolKind::Const } else { SymbolKind::Let };
    if !ctx.scopes.define(ctx.scope, Symbol::new(name, var_t, skind, stmt.span.line, stmt.span.col, *is_private)) { ctx.span_error(stmt.span, "TY101", format!("Duplicate variable '{name}' in scope")); return; }
    ctx.flow.facts.invalidate_var(name);
    if value.is_some()
    {
        ctx.flow.unassigned.remove(name);
        if let Some(src) = alias_src { ctx.flow.fn_aliases.insert(name.clone(), src); } else { ctx.flow.fn_aliases.remove(name); }
        if let Some(nt) = narrowed_t { ctx.flow.facts.set_var_type(name.clone(), nt); }
    }
    else { ctx.flow.unassigned.insert(name.clone()); ctx.flow.fn_aliases.remove(name); }
}

/// Check reassignment, augmented assignment, attribute/subscript, or tuple unpacking.
pub(crate) fn check_assign(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::Assign { target, value, op } = &stmt.kind else { return; };
    let op_s = op.as_deref();
    match &target.kind
    {
        ExprKind::Name(id) => assign_name(id, Ok(value), op_s, target.span, ctx),
        ExprKind::Attribute { value: obj, attr } => assign_attr(target, obj, attr, Ok(value), op_s, ctx),
        ExprKind::Subscript { value: cont, slice } => check_assign_subscript(target, cont, slice, value, op_s, stmt.span, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) => assign_unpack(elts, &resolve_type(&check_expr(value, ctx, None), &ctx.type_env), value, stmt.span, ctx),
        _ => { check_expr(value, ctx, None); ctx.span_error(stmt.span, "TY204", "Unsupported assignment target"); }
    }
}

/// Check chained assignment `a = b = expr` (`#8`, `#32`).
pub(crate) fn check_assign_chain(targets: &[Expr], value: &Expr, stmt_span: Span, ctx: &mut CheckContext)
{
    let val_t = resolve_type(&check_expr(value, ctx, None), &ctx.type_env);
    for t in targets { assign_target_val(t, &val_t, value, stmt_span, ctx); }
}

pub(crate) fn assign_target_val(target: &Expr, val_t: &TType, val_expr: &Expr, span: Span, ctx: &mut CheckContext)
{
    match &target.kind
    {
        ExprKind::Name(id) => assign_name(id, Err((val_t, val_expr)), None, target.span, ctx),
        ExprKind::Attribute { value: obj, attr } => assign_attr(target, obj, attr, Err((val_t, val_expr)), None, ctx),
        ExprKind::Subscript { value: cont, slice } => assign_subscript_val(cont, slice, val_t, val_expr, span, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) => assign_unpack(elts, val_t, val_expr, span, ctx),
        _ => ctx.span_error(target.span, "TY204", "Unsupported assignment target"),
    }
}

fn assign_name(id: &str, rhs: Result<&Expr, (&TType, &Expr)>, op: Option<&str>, span: Span, ctx: &mut CheckContext)
{
    if ctx.in_func && !ctx.fn_explicit_outer.contains(id) && ctx.scopes.lookup_since(ctx.scope, ctx.fn_scope, id).is_none() && ctx.fn_local_decls.contains(id)
    {
        if let Ok(v) = rhs { check_expr(v, ctx, None); }
        ctx.span_error(span, "TY202", format!("Local variable '{id}' referenced before declaration")); return;
    }
    let Some(sym) = ctx.scopes.lookup(ctx.scope, id).cloned() else
    {
        if let Ok(v) = rhs { check_expr(v, ctx, None); }
        crate::analysis::scope::checks::report_undeclared_var(id, op, span, ctx);
        return;
    };
    let alias_src = if ctx.in_func { match rhs { Ok(Expr { kind: ExprKind::Name(src), .. }) if ctx.closure_flow.knows_nested(ctx.resolve_fn_alias(src)) => Some(src.clone()), _ => None } } else { None };
    if !check_not_const_rebind(id, span, ctx) { if let Ok(v) = rhs { check_expr(v, ctx, None); } return; }
    let assigned_t = match (op, rhs)
    {
        (Some(op_s), Ok(val)) =>
        {
            if ctx.flow.unassigned.contains(id) { ctx.span_error(span, "TY202", format!("Variable '{id}' may be unbound")); }
            let (cur_t, vt) = (ctx.lookup_var(id).unwrap_or_else(|| sym.ty.clone()), check_expr(val, ctx, None));
            let rt = aug_binop(op_s).map(|b| check_aug_dunder(b, &cur_t, &vt, val, ctx).unwrap_or_else(|| check_bin_op(b, &cur_t, &vt, val, val, ctx))).unwrap_or(TType::Unknown);
            if !is_assignable(&rt, &sym.ty, &ctx.type_env) { ctx.expr_error(val, "TY204", "Augmented assignment type mismatch"); }
            rt
        }
        (None, Ok(val)) =>
        {
            let vt = check_expr(val, ctx, Some(&sym.ty));
            if !is_assignable(&vt, &sym.ty, &ctx.type_env) { let (sa, sb) = format_type_pair(&vt, &sym.ty, &ctx.type_env, &ctx.filename); report_type_mismatch(val, &vt, &sym.ty, format!("Cannot assign '{sa}' to '{id}' ({sb})"), ctx); }
            vt
        }
        (_, Err((vt, ve))) =>
        {
            if !is_assignable(vt, &sym.ty, &ctx.type_env) { let (sa, sb) = format_type_pair(vt, &sym.ty, &ctx.type_env, &ctx.filename); report_type_mismatch(ve, vt, &sym.ty, format!("Cannot assign '{sa}' to '{id}' ({sb})"), ctx); }
            vt.clone()
        }
    };
    ctx.on_var_write(id, &sym.ty, &assigned_t, alias_src.as_deref());
}

fn check_rhs_assign(rhs: Result<&Expr, (&TType, &Expr)>, op: Option<&str>, read_t: &TType, dst_t: &TType, target: &Expr, label: &str, ctx: &mut CheckContext)
{
    let (vt, span_e) = match (op, rhs)
    {
        (Some(op_s), Ok(v)) => { let r = check_expr(v, ctx, None); (aug_binop(op_s).map(|b| check_aug_dunder(b, read_t, &r, target, ctx).unwrap_or_else(|| check_bin_op(b, read_t, &r, v, target, ctx))).unwrap_or(TType::Unknown), v) }
        (None, Ok(v)) => (check_expr(v, ctx, Some(dst_t)), v),
        (_, Err((t, e))) => (t.clone(), e),
    };
    if !is_assignable(&vt, dst_t, &ctx.type_env) { let (_, sb) = format_type_pair(&vt, dst_t, &ctx.type_env, &ctx.filename); report_type_mismatch(span_e, &vt, dst_t, format!("{label} expects '{sb}'"), ctx); }
}

pub(super) fn assign_attr(target: &Expr, obj_expr: &Expr, attr: &str, rhs: Result<&Expr, (&TType, &Expr)>, op: Option<&str>, ctx: &mut CheckContext)
{
    let raw_obj = check_expr(obj_expr, ctx, None);
    let Some(obj_t) = require_usable(&raw_obj, obj_expr, "mutate", ctx) else { if let Ok(v) = rhs { check_expr(v, ctx, None); } return; };
    let targets = crate::analysis::stmt::assign_union::expand_write_targets(&obj_t, &ctx.type_env);
    if targets.len() > 1 { crate::analysis::stmt::assign_union::check_union_attr_write(&targets, target, attr, rhs, op, ctx); return; }
    let (frozen, prop_opt) = inspect_class_attr(&obj_t, attr, &ctx.type_env, &mut BTreeSet::new());
    let enum_init_ok = ctx.in_enum_init && matches!(&obj_expr.kind, ExprKind::Name(n) if n == "self");
    if frozen && !enum_init_ok { ctx.expr_error(target, "TY204", format!("Cannot assign to field '{attr}' of frozen dataclass")); if let Ok(v) = rhs { check_expr(v, ctx, None); } return; }
    if let Some((ow_id, ow_name, prop)) = prop_opt
    {
        if prop.is_private && ctx.in_class.as_deref() != Some(ow_id.as_str()) { ctx.expr_error(target, "TY211", format!("Member '{attr}' is private to class '{ow_name}'")); }
        if !prop.has_setter { ctx.expr_error(target, "TY204", format!("Property '{attr}' has no setter")); if let Ok(v) = rhs { check_expr(v, ctx, None); } return; }
        let set_t = prop.setter_ty.as_ref().unwrap_or(&prop.ty);
        check_rhs_assign(rhs, op, &prop.ty, set_t, target, &format!("Property '{attr}'"), ctx);
        crate::analysis::effects::invalidate_member(&obj_t, attr, ctx); return;
    }
    let attr_t = resolve_attribute(&obj_t, attr, target, ctx);
    if matches!(attr_t, TType::Never) { if let Ok(v) = rhs { check_expr(v, ctx, None); } return; }
    if let TType::Class(_) = &obj_t { if crate::analysis::type_subst::collect_class_bundle(&obj_t, &ctx.type_env).attrs.get(attr).is_some_and(|f| f.is_class_var) { ctx.expr_error(target, "TY204", format!("Cannot assign to ClassVar '{attr}' via instance")); if let Ok(v) = rhs { check_expr(v, ctx, None); } return; } }
    check_rhs_assign(rhs, op, &attr_t, &attr_t, target, &format!("Attribute '{attr}'"), ctx);
}

/// Check `del target` (`#8`, `#26`, `#50`).
pub(crate) fn check_del_target(target: &Expr, ctx: &mut CheckContext)
{
    match &target.kind
    {
        ExprKind::Name(id) =>
        {
            if !check_not_const_rebind(id, target.span, ctx) { return; }
            if ctx.scopes.lookup(ctx.scope, id).is_none()
            {
                if lookup_builtin_value(id).is_some() { ctx.expr_error(target, "TY203", format!("Cannot delete built-in '{id}'")); }
                else { crate::analysis::scope::checks::report_undeclared_var(id, Some("del"), target.span, ctx); }
            }
            else { if ctx.flow.unassigned.contains(id) { ctx.expr_error(target, "TY202", format!("Variable '{id}' may be unbound")); } ctx.on_var_delete(id); }
        }
        ExprKind::Subscript { value: cont, slice } =>
        {
            let Some(ct) = check_sub_usable(cont, "delete from", ctx) else { return; };
            let key_t = match slice.as_ref() { SubscriptSlice::Index(idx) => check_expr(idx, ctx, None), SubscriptSlice::Slice { lower, upper, step } => { for p in [lower, upper, step].into_iter().flatten() { check_expr(p, ctx, None); } crate::analysis::builtins_types::slice_class_type() } };
            if matches!(ct, TType::Tuple { .. } | TType::Range | TType::Primitive(Primitive::Str | Primitive::Bytes)) { ctx.expr_error(target, "TY204", format!("Cannot delete item from immutable '{}'", format_type(&ct))); }
            else if matches!(ct, TType::Class(_) | TType::Interface(_))
            {
                let b = crate::analysis::type_subst::collect_class_bundle(&ct, &ctx.type_env);
                if let Some(dm) = b.methods.get("__delitem__") { let s = crate::types::struct_sub::strip_self_for(dm, b.static_methods.contains("__delitem__")); if let Some(p0) = s.params.first() { if !s.any_params && !is_assignable(&key_t, &p0.ty, &ctx.type_env) { ctx.expr_error(target, "TY204", format!("__delitem__ expects '{}', got '{}'", format_type(&p0.ty), format_type(&key_t))); } } }
                else { ctx.expr_error(target, "TY204", format!("Type '{}' does not support item deletion", format_type(&ct))); }
            }
            check_del_typed_dict(&ct, slice, target, ctx); crate::analysis::effects::invalidate_dunders(&ct, &["__delitem__"], ctx);
            if matches!(ct, TType::Dict(_, _)) { if let SubscriptSlice::Index(idx) = slice.as_ref() { if let Some(it) = ctx.expr_types.get(&idx.id).cloned() { crate::analysis::effects::invalidate_nested_dunders(&it, &["__hash__", "__eq__"], ctx); } } }
            crate::analysis::effects::invalidate_dict_alias(&ct, cont, ctx);
        }
        ExprKind::Attribute { value: obj, attr } =>
        {
            let ot = resolve_type(&check_expr(obj, ctx, None), &ctx.type_env);
            let ts = crate::analysis::stmt::assign_union::expand_write_targets(&ot, &ctx.type_env);
            if ts.len() > 1 { crate::analysis::stmt::assign_union::check_union_del_attr(&ts, target, attr, ctx); return; }
            let (frz, prop) = inspect_class_attr(&ot, attr, &ctx.type_env, &mut BTreeSet::new());
            if frz { ctx.expr_error(target, "TY204", format!("Cannot delete field '{attr}' of frozen dataclass")); }
            else { resolve_attribute(&ot, attr, target, ctx); if prop.is_some() { crate::analysis::effects::invalidate_member(&ot, attr, ctx); } }
        }
        ExprKind::Tuple(es) | ExprKind::List(es) => for e in es { check_del_target(e, ctx); },
        _ => ctx.expr_error(target, "TY204", "Invalid del target"),
    }
}
