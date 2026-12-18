//! Variable declaration and assignment checking for Tython.

use std::collections::BTreeSet;

use crate::analysis::_assign_sub::check_assign_subscript;
use crate::analysis::_ops_check::check_bin_op;
use crate::analysis::builtins::{is_possibly_none, resolve_attribute};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::narrowing::drop_var_facts;
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::analysis::type_resolve::resolve_type_node;
use crate::syntax::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind, VarKind};
use crate::syntax::token::Span;
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::TType;

fn aug_binop(op: &str) -> Option<BinOp>
{
    match op
    {
        "+=" => Some(BinOp::Add), "-=" => Some(BinOp::Sub), "*=" => Some(BinOp::Mult),
        "/=" => Some(BinOp::Div), "//=" => Some(BinOp::FloorDiv), "%=" => Some(BinOp::Mod),
        "**=" => Some(BinOp::Pow), "&=" => Some(BinOp::BitAnd), "|=" => Some(BinOp::BitOr),
        "^=" => Some(BinOp::BitXor), ">>=" => Some(BinOp::RShift), "<<=" => Some(BinOp::LShift),
        "@=" => Some(BinOp::MatMult),
        _ => None,
    }
}

fn kind_label(k: SymbolKind) -> &'static str
{
    match k
    {
        SymbolKind::Const => "const", SymbolKind::Let => "let", SymbolKind::Param => "param",
        SymbolKind::Func => "func", SymbolKind::Class => "class", SymbolKind::Interface => "interface",
        SymbolKind::TypeAlias => "type_alias", SymbolKind::Import => "import",
    }
}

/// Check a `const`/`let`/typed declaration and register it in `ctx.scopes`.
pub(crate) fn check_var_decl(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::VarDecl { kind, name, type_ann, value, is_private } = &stmt.kind else { return; };
    let empty_tp = BTreeSet::new();
    let ann_t = type_ann.as_ref().map(|ann|
    {
        resolve_type_node(ann, &ctx.type_env, &mut ctx.diagnostics, &ctx.filename, &empty_tp, None)
    });
    let var_t = if let Some(val) = value
    {
        let val_t = check_expr(val, ctx, ann_t.as_ref());
        if let Some(ref ann) = ann_t
        {
            if !is_assignable(&val_t, ann, &ctx.type_env)
            {
                ctx.expr_error(val, "TY204", format!("Cannot assign '{}' to '{}'", format_type(&val_t), format_type(ann)));
            }
            ann.clone()
        }
        else { val_t }
    }
    else { ann_t.unwrap_or(TType::Unknown) };

    ctx.var_types.insert(stmt.id, var_t.clone());
    let skind = if *kind == VarKind::Const { SymbolKind::Const } else { SymbolKind::Let };
    let sym = Symbol::new(name, var_t, skind, stmt.span.line, stmt.span.col, *is_private);
    if !ctx.scopes.define(ctx.scope, sym)
    {
        ctx.span_error(stmt.span, "TY101", format!("Duplicate variable '{name}' in scope"));
    }
}

/// Check reassignment, augmented assignment, attribute/subscript, or tuple unpacking.
pub(crate) fn check_assign(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::Assign { target, value, op } = &stmt.kind else { return; };
    match &target.kind
    {
        ExprKind::Name(id) => assign_name(id, value, op.as_deref(), stmt.span, ctx),
        ExprKind::Attribute { value: obj_expr, attr } => assign_attr(target, obj_expr, attr, value, ctx),
        ExprKind::Subscript { value: cont, slice } => check_assign_subscript(cont, slice, value, stmt.span, ctx),
        ExprKind::Tuple(elts) | ExprKind::List(elts) =>
        {
            let raw = check_expr(value, ctx, None);
            let val_t = resolve_type(&raw, &ctx.type_env);
            assign_unpack(elts, &val_t, stmt.span, ctx);
        }
        _ =>
        {
            check_expr(value, ctx, None);
            ctx.span_error(stmt.span, "TY204", "Unsupported assignment target");
        }
    }
}

fn assign_name(id: &str, value: &Expr, op: Option<&str>, span: Span, ctx: &mut CheckContext)
{
    let Some(sym) = ctx.scopes.lookup(ctx.scope, id).cloned() else
    {
        check_expr(value, ctx, None);
        ctx.span_error(span, "TY202", format!("Undeclared variable '{id}'"));
        return;
    };
    if !matches!(sym.kind, SymbolKind::Let | SymbolKind::Param)
    {
        check_expr(value, ctx, None);
        ctx.span_error(span, "TY203", format!("Cannot reassign {} '{id}'", kind_label(sym.kind)));
        return;
    }
    if let Some(op_s) = op
    {
        let cur_t = ctx.lookup_var(id).unwrap_or_else(|| sym.ty.clone());
        let val_t = check_expr(value, ctx, None);
        let res_t = if let Some(bop) = aug_binop(op_s) { check_bin_op(bop, &cur_t, &val_t, value, ctx) } else { TType::Unknown };
        if !is_assignable(&res_t, &sym.ty, &ctx.type_env)
        {
            ctx.expr_error(value, "TY204", "Augmented assignment type mismatch");
        }
    }
    else
    {
        let val_t = check_expr(value, ctx, Some(&sym.ty));
        if !is_assignable(&val_t, &sym.ty, &ctx.type_env)
        {
            ctx.expr_error(value, "TY204", format!("Cannot assign '{}' to '{id}' ({})", format_type(&val_t), format_type(&sym.ty)));
        }
    }
    ctx.facts = drop_var_facts(&ctx.facts, id);
}

fn check_target_usable(obj_t: &TType, expr: &Expr, ctx: &mut CheckContext) -> bool
{
    if matches!(obj_t, TType::Unknown)
    {
        ctx.expr_error(expr, "TY205", "Cannot mutate 'unknown' without narrowing");
        return false;
    }
    if is_possibly_none(obj_t)
    {
        ctx.expr_error(expr, "TY206", "Cannot mutate possibly None value");
        return false;
    }
    true
}

fn assign_attr(target: &Expr, obj_expr: &Expr, attr: &str, value: &Expr, ctx: &mut CheckContext)
{
    let raw = check_expr(obj_expr, ctx, None);
    let obj_t = resolve_type(&raw, &ctx.type_env);
    if !check_target_usable(&obj_t, obj_expr, ctx)
    {
        check_expr(value, ctx, None);
        return;
    }
    let attr_t = resolve_attribute(&obj_t, attr, target, ctx);
    if matches!(attr_t, TType::Never)
    {
        check_expr(value, ctx, None);
        return;
    }
    let val_t = check_expr(value, ctx, Some(&attr_t));
    if !is_assignable(&val_t, &attr_t, &ctx.type_env)
    {
        ctx.expr_error(value, "TY204", format!("Attribute '{attr}' expects '{}'", format_type(&attr_t)));
    }
}

fn assign_unpack(elts: &[Expr], val_t: &TType, span: Span, ctx: &mut CheckContext)
{
    let elem_ts: Vec<TType> = match val_t
    {
        TType::Tuple { elems, variadic: false } if elems.len() == elts.len() => elems.clone(),
        _ => vec![TType::Unknown; elts.len()],
    };
    for (sub, et) in elts.iter().zip(elem_ts.iter())
    {
        if let ExprKind::Name(id) = &sub.kind
        {
            match ctx.scopes.lookup(ctx.scope, id).cloned()
            {
                None => ctx.span_error(span, "TY202", format!("Undeclared variable '{id}'")),
                Some(sym) if sym.kind == SymbolKind::Const => ctx.span_error(span, "TY203", format!("Cannot reassign const '{id}'")),
                Some(sym) if !is_assignable(et, &sym.ty, &ctx.type_env) =>
                {
                    ctx.span_error(span, "TY204", format!("Incompatible unpack type for '{id}'"));
                }
                _ => {}
            }
            ctx.facts = drop_var_facts(&ctx.facts, id);
        }
    }
}
