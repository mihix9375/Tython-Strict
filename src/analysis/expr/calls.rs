//! Call, constructor, instance `__call__`, and single-eval attribute dispatch for Tython.

use std::collections::{HashMap, HashSet};

use crate::analysis::builtins::{resolve_attribute, FORBIDDEN_CALLS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::builtins_call::check_special_builtin;
use crate::analysis::expr::call_args::check_func_args;
use crate::analysis::expr::call_dispatch::{check_class_call, check_instance_call};
use crate::analysis::expr::call_extra::{check_dataclass_field, unify_tv};
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::dict_get::check_dict_get_on;
use crate::analysis::expr::guard::require_usable;
use crate::analysis::expr::hof::check_list_sort_on;
use crate::analysis::expr::lambda::check_lambda_iife;
use crate::analysis::expr::methods_scalar::unbound_builtin_method;
use crate::analysis::type_subst::substitute_type_vars;
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::query::{contains_unknown, is_possibly_none};
use crate::types::subtyping::{is_assignable, resolve_type};
use crate::types::typesys::{make_union, TType};

/// Type-check a function, method, builtin, lambda IIFE, or class constructor call.
pub(crate) fn check_call_expr(
    call: &Expr, func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if let ExprKind::Lambda { params, body } = &func.kind
    {
        return check_lambda_iife(call, func, params, body, args, keywords, ctx, expected);
    }
    if let ExprKind::Name(name) = &func.kind
    {
        if FORBIDDEN_CALLS.contains(&name.as_str())
        {
            ctx.expr_error(call, "TY301", format!("Forbidden dynamic call '{name}'"));
            return TType::Never;
        }
        if let Some(special) = check_special_builtin(name, call, args, keywords, ctx, expected) { return special; }
        if let Some(st_res) = crate::analysis::expr::call_stdlib::try_check_stdlib_call(func, call, args, keywords, ctx) { return st_res; }
        if ctx.is_dc_field(name) { return check_dataclass_field(call, args, keywords, ctx, expected); }
        if ctx.dc_aliases.is_dc_replace(name) { return crate::analysis::decls::dataclass::check_dataclass_replace(call, args, keywords, ctx); }
    }
    let raw_callee = if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if let Some(st_res) = crate::analysis::expr::call_stdlib::try_check_stdlib_call(func, call, args, keywords, ctx) { return st_res; }
        if matches!(attr.as_str(), "field" | "replace")
        {
            if let ExprKind::Name(m) = &value.kind
            {
                if ctx.is_dc_mod(m)
                {
                    if attr == "field" { return check_dataclass_field(call, args, keywords, ctx, expected); }
                    return crate::analysis::decls::dataclass::check_dataclass_replace(call, args, keywords, ctx);
                }
            }
        }
        if let ExprKind::Name(n) = &value.kind
        {
            if ctx.scopes.lookup(ctx.scope, n).is_none()
            {
                if let Some(m) = unbound_builtin_method(n, attr)
                {
                    ctx.expr_types.insert(func.id, m.clone());
                    let ret = dispatch_callee(&m, func, call, args, keywords, ctx, expected);
                    crate::analysis::expr::runtime_checks::check_direct_call_extras(func, args, call, ctx);
                    return ret;
                }
            }
        }
        let raw_recv = check_expr(value, ctx, None);
        let Some(recv_t) = require_usable(&raw_recv, value, &format!("access '.{attr}' on"), ctx) else
        {
            for a in args { check_expr(a, ctx, None); }
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            return TType::Never;
        };
        if matches!(attr.as_str(), "get" | "pop")
        {
            if let Some(got) = check_dict_get_on(&recv_t, call, args, keywords, attr == "pop", expected, ctx) { return got; }
        }
        if attr == "sort"
        {
            if let Some(r) = check_list_sort_on(&recv_t, call, args, keywords, ctx) { return r; }
        }
        let attr_t = resolve_attribute(&recv_t, attr, func, ctx);
        ctx.expr_types.insert(func.id, attr_t.clone());
        attr_t
    }
    else
    {
        check_expr(func, ctx, None)
    };
    let callee_t = resolve_type(&raw_callee, &ctx.type_env);
    let ret = dispatch_callee(&callee_t, func, call, args, keywords, ctx, expected);
    crate::analysis::expr::runtime_checks::check_direct_call_extras(func, args, call, ctx);
    if !ctx.in_func && ctx.checking_top_level
    {
        crate::analysis::dep_order::check_call_order(func, args, keywords, &callee_t, call.span, ctx);
    }
    ret
}

fn dispatch_callee(
    callee_t: &TType, func: &Expr, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if matches!(callee_t, TType::Never | TType::Error)
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        return callee_t.clone();
    }
    if contains_unknown(callee_t, &ctx.type_env)
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        ctx.expr_error(call, "TY205", "Cannot call value of type 'unknown' without narrowing");
        return TType::Never;
    }
    if is_possibly_none(callee_t)
    {
        let msg = format!("Cannot call possibly None value of type '{}'", format_type(callee_t));
        if let Some(h) = crate::analysis::expr::guard::nullable_attr_hint(call, ctx) { ctx.span_error_hint(call.span, "TY206", msg, h); }
        else { ctx.expr_error(call, "TY206", msg); }
        return TType::Never;
    }
    match callee_t
    {
        TType::Type(inner) => match resolve_type(inner, &ctx.type_env)
        {
            TType::Class(cls) => check_class_call(&cls, call, args, keywords, ctx, expected, crate::analysis::decls::overload_check::is_direct_class_expr(func, ctx)),
            TType::TypedDict(shape) => crate::analysis::decls::legacy_bind::check_typeddict_ctor(&shape, call, args, keywords, ctx),
            TType::Union(ms) if crate::types::_union_base::is_class_union(&TType::Union(ms.clone()), &ctx.type_env) =>
                make_union(ms.iter().map(|m| dispatch_callee(&TType::Type(Box::new(m.clone())), func, call, args, keywords, ctx, expected)).collect()),
            TType::Unknown => { for a in args { check_expr(a, ctx, None); } for (_, kv) in keywords { check_expr(kv, ctx, None); } TType::Unknown }
            TType::Error => { for a in args { check_expr(a, ctx, None); } for (_, kv) in keywords { check_expr(kv, ctx, None); } TType::Error }
            other => { ctx.expr_error(call, "TY204", format!("Type 'type[{}]' is not callable", format_type(&other))); TType::Never }
        },
        TType::Class(_) | TType::Interface(_) => check_instance_call(callee_t, call, args, keywords, ctx),
        TType::Func(fn_t) => check_func_args(fn_t, call, args, keywords, ctx),
        TType::Union(ms) =>
        {
            let mark = ctx.diagnostics.len(); let saved = ctx.flow.clone(); let mut out = Vec::new();
            for (i, m) in ms.iter().enumerate() { if i > 0 { ctx.flow = saved.clone(); } out.push(dispatch_callee(&resolve_type(m, &ctx.type_env), func, call, args, keywords, ctx, expected)); }
            crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); make_union(out)
        }
        _ =>
        {
            for a in args { check_expr(a, ctx, None); }
            for (_, kv) in keywords { check_expr(kv, ctx, None); }
            ctx.expr_error(call, "TY204", format!("Type '{}' is not callable", format_type(callee_t)));
            TType::Never
        }
    }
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
        let (sa, sb) = crate::types::format::format_type_pair(arg_t, &exp, &ctx.type_env, &ctx.filename);
        crate::analysis::expr::guard::report_type_mismatch(err_node, arg_t, &exp, format!("Argument type '{sa}' incompatible with '{sb}'"), ctx);
    }
}
