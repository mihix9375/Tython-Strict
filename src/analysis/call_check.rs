//! Call, constructor, instance `__call__`, and generic invocation checking for Tython.

use std::collections::{HashMap, HashSet};

use crate::analysis::_builtin_calls::{check_dict_get, check_special_builtin};
use crate::analysis::_call_args::check_func_args;
use crate::analysis::_call_extra::{check_dataclass_field, unify_tv};
use crate::analysis::_hof_calls::check_list_sort;
use crate::analysis::_lambda_check::check_lambda_iife;
use crate::analysis::builtins::{is_possibly_none, strip_self, FORBIDDEN_CALLS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{collect_class_bundle, collect_class_members, find_private_owner, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FuncType, TType};

/// Type-check a function, method, builtin, lambda IIFE, or class constructor call.
pub(crate) fn check_call_expr(
    call: &Expr, func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if let ExprKind::Lambda { params, body } = &func.kind
    {
        return check_lambda_iife(call, func, params, body, args, keywords, ctx);
    }
    if let ExprKind::Name(name) = &func.kind
    {
        if FORBIDDEN_CALLS.contains(&name.as_str())
        {
            ctx.expr_error(call, "TY301", format!("Forbidden dynamic call '{name}'"));
            return TType::Never;
        }
        if let Some(special) = check_special_builtin(name, call, args, keywords, ctx, expected) { return special; }
        if ctx.is_dc_field(name) { return check_dataclass_field(call, args, keywords, ctx, expected); }
        if ctx.dc_aliases.is_dc_replace(name) { return crate::analysis::_dc_extra::check_dataclass_replace(call, args, keywords, ctx); }
    }
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if matches!(attr.as_str(), "get" | "pop") { if let Some(got) = check_dict_get(call, value, args, keywords, attr == "pop", ctx) { return got; } }
        if attr == "sort" { if let Some(r) = check_list_sort(call, value, args, keywords, ctx) { return r; } }
        if matches!(attr.as_str(), "field" | "replace")
        {
            if let ExprKind::Name(m) = &value.kind
            {
                if ctx.is_dc_mod(m)
                {
                    if attr == "field" { return check_dataclass_field(call, args, keywords, ctx, expected); }
                    return crate::analysis::_dc_extra::check_dataclass_replace(call, args, keywords, ctx);
                }
            }
        }
    }
    let raw_callee = check_expr(func, ctx, None);
    let callee_t = resolve_type(&raw_callee, &ctx.type_env);
    let ret = dispatch_callee(&callee_t, call, args, keywords, ctx, expected);
    crate::analysis::_order_check_ext::check_direct_call_extras(func, args, call, ctx);
    if !ctx.in_func && ctx.checking_top_level
    {
        crate::analysis::_order_check::check_call_order(func, args, keywords, &callee_t, call.span, ctx);
    }
    ret
}

fn dispatch_callee(
    callee_t: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if matches!(callee_t, TType::Never) { return TType::Never; }
    if matches!(callee_t, TType::Unknown)
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        ctx.expr_error(call, "TY205", "Cannot call value of type 'unknown' without narrowing");
        return TType::Never;
    }
    if is_possibly_none(callee_t)
    {
        ctx.expr_error(call, "TY206", format!("Cannot call possibly None value of type '{}'", format_type(callee_t)));
        return TType::Never;
    }
    match callee_t
    {
        TType::Type(inner) => match resolve_type(inner, &ctx.type_env)
        {
            TType::Class(cls) => check_class_call(&cls, call, args, keywords, ctx, expected),
            TType::Unknown =>
            {
                for a in args { check_expr(a, ctx, None); }
                for (_, kv) in keywords { check_expr(kv, ctx, None); }
                TType::Unknown
            }
            other =>
            {
                ctx.expr_error(call, "TY204", format!("Type 'type[{}]' is not callable", format_type(&other)));
                TType::Unknown
            }
        },
        TType::Class(_) | TType::Interface(_) => check_instance_call(callee_t, call, args, keywords, ctx),
        TType::Func(fn_t) => check_func_args(fn_t, call, args, keywords, ctx),
        TType::Union(ms) => make_union(ms.iter().map(|m| dispatch_callee(&resolve_type(m, &ctx.type_env), call, args, keywords, ctx, expected)).collect()),
        _ =>
        {
            for a in args { check_expr(a, ctx, None); }
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            ctx.expr_error(call, "TY204", format!("Type '{}' is not callable", format_type(callee_t)));
            TType::Unknown
        }
    }
}

fn check_instance_call(
    inst_t: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    if let TType::Class(_) = inst_t
    {
        if let Some(owner) = find_private_owner(inst_t, "__call__", &ctx.type_env)
        {
            if ctx.in_class.as_deref() != Some(owner.as_str())
            {
                ctx.expr_error(call, "TY211", format!("Member '__call__' is private to class '{owner}'"));
            }
        }
    }
    let b = collect_class_bundle(inst_t, &ctx.type_env);
    if let Some(c_fn) = b.methods.get("__call__")
    {
        let stripped = strip_self_for(c_fn, b.static_methods.contains("__call__"));
        return check_func_args(&stripped, call, args, keywords, ctx);
    }
    for a in args { check_expr(a, ctx, None); }
    for (_, kv) in keywords { check_expr(kv, ctx, None); }
    ctx.expr_error(call, "TY204", format!("Type '{}' is not callable", format_type(inst_t)));
    TType::Unknown
}

fn check_class_call(
    cls: &ClassType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    let cls_t = TType::Class(cls.clone());
    if let Some(owner) = find_private_owner(&cls_t, "__init__", &ctx.type_env)
    {
        if ctx.in_class.as_deref() != Some(owner.as_str())
        {
            ctx.expr_error(call, "TY211", format!("Member '__init__' is private to class '{owner}'"));
        }
    }
    let (_, methods) = collect_class_members(&cls_t, &ctx.type_env);
    let ret_t = if let Some(init) = methods.get("__init__")
    {
        let stripped = if cls.static_methods.contains("__init__") { strip_self_for(init, true) } else { strip_self(init) };
        let init_fn = FuncType { params: stripped.params, ret: Box::new(cls_t.clone()), type_params: cls.type_params.clone(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() };
        check_func_args(&init_fn, call, args, keywords, ctx)
    }
    else
    {
        if !args.is_empty() || !keywords.is_empty()
        {
            for a in args { check_expr(a, ctx, None); }
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            ctx.expr_error(call, "TY204", format!("{}() takes no arguments", cls.name));
        }
        cls_t
    };
    finalize_class_type_args(ret_t, cls, expected, &ctx.type_env)
}

fn finalize_class_type_args(ret_t: TType, cls: &ClassType, expected: Option<&TType>, env: &TypeEnv) -> TType
{
    let TType::Class(mut rc) = ret_t else { return ret_t; };
    if rc.type_params.is_empty() { return TType::Class(rc); }
    let exp_args = expected.and_then(|e| match resolve_type(e, env) { TType::Class(ec) if ec.name == cls.name && ec.type_args.len() == cls.type_params.len() => Some(ec.type_args), _ => None });
    rc.type_args = exp_args.unwrap_or_else(|| vec![TType::Unknown; rc.type_params.len()]);
    rc.type_params.clear();
    TType::Class(rc)
}

pub(crate) fn check_typed_val(
    err_node: &Expr, arg_t: &TType, param_t: &TType, ctx: &mut CheckContext,
    mapping: &mut HashMap<String, TType>, infer_tv: bool,
)
{
    if infer_tv { let mut locked = HashSet::new(); unify_tv(param_t, arg_t, mapping, &mut locked, false, &ctx.type_env); }
    let exp = if mapping.is_empty() { param_t.clone() } else { substitute_type_vars(param_t, mapping) };
    if !is_assignable(arg_t, &exp, &ctx.type_env)
    {
        ctx.expr_error(err_node, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(arg_t), format_type(&exp)));
    }
}
