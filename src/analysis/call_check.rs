//! Call, constructor, and generic function invocation checking for Tython.

use std::collections::HashMap;

use crate::analysis::_builtin_calls::{check_dict_get, check_special_builtin};
use crate::analysis::_call_args::check_func_args;
use crate::analysis::builtins::{is_possibly_none, strip_self, FORBIDDEN_CALLS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{collect_class_members, find_private_owner, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{make_union, ClassType, FuncType, TType};

/// Type-check a function, method, builtin, or class constructor call.
pub(crate) fn check_call_expr(
    call: &Expr, func: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>,
) -> TType
{
    if let ExprKind::Name(name) = &func.kind
    {
        if FORBIDDEN_CALLS.contains(&name.as_str())
        {
            ctx.expr_error(call, "TY301", format!("Forbidden dynamic call '{name}'"));
            return TType::Never;
        }
        if let Some(special) = check_special_builtin(name, call, args, keywords, ctx, expected)
        {
            return special;
        }
    }
    if let ExprKind::Attribute { value, attr } = &func.kind
    {
        if attr == "get"
        {
            if let Some(got) = check_dict_get(call, value, args, keywords, ctx) { return got; }
        }
    }
    let raw_callee = check_expr(func, ctx, None);
    let callee_t = resolve_type(&raw_callee, &ctx.type_env);
    dispatch_callee(&callee_t, call, args, keywords, ctx)
}

fn dispatch_callee(
    callee_t: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    if matches!(callee_t, TType::Never) { return TType::Never; }
    if matches!(callee_t, TType::Unknown)
    {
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
            TType::Class(cls) => check_class_call(&cls, call, args, keywords, ctx),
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
        TType::Class(cls) => check_class_call(cls, call, args, keywords, ctx),
        TType::Func(fn_t) => check_func_args(fn_t, call, args, keywords, ctx),
        TType::Union(ms) =>
        {
            let parts: Vec<TType> = ms.iter().map(|m| dispatch_callee(m, call, args, keywords, ctx)).collect();
            make_union(parts)
        }
        _ =>
        {
            ctx.expr_error(call, "TY204", format!("Type '{}' is not callable", format_type(callee_t)));
            TType::Unknown
        }
    }
}

fn check_class_call(
    cls: &ClassType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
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
    if let Some(init) = methods.get("__init__")
    {
        let stripped = if cls.static_methods.contains("__init__") { strip_self_for(init, true) } else { strip_self(init) };
        let init_fn = FuncType { params: stripped.params, ret: Box::new(cls_t), type_params: cls.type_params.clone(), is_async: false };
        return check_func_args(&init_fn, call, args, keywords, ctx);
    }
    if let Some(dc_params) = ctx.dataclass_params.get(&cls.name).cloned()
    {
        let dc_fn = FuncType { params: dc_params, ret: Box::new(cls_t), type_params: cls.type_params.clone(), is_async: false };
        return check_func_args(&dc_fn, call, args, keywords, ctx);
    }
    if !args.is_empty() || !keywords.is_empty()
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        ctx.expr_error(call, "TY204", format!("{}() takes no arguments", cls.name));
    }
    cls_t
}

pub(crate) fn check_typed_val(
    err_node: &Expr, arg_t: &TType, param_t: &TType, ctx: &mut CheckContext,
    mapping: &mut HashMap<String, TType>, infer_tv: bool,
)
{
    if infer_tv { unify_tv(param_t, arg_t, mapping, &ctx.type_env); }
    let exp = if mapping.is_empty() { param_t.clone() } else { substitute_type_vars(param_t, mapping) };
    if !is_assignable(arg_t, &exp, &ctx.type_env)
    {
        ctx.expr_error(err_node, "TY204", format!("Argument type '{}' incompatible with '{}'", format_type(arg_t), format_type(&exp)));
    }
}

/// Unify type variables in `pat` against concrete `arg` type.
pub(crate) fn unify_tv(pat: &TType, arg: &TType, mapping: &mut HashMap<String, TType>, env: &TypeEnv)
{
    match (pat, arg)
    {
        (TType::TypeVar { name, .. }, _) =>
        {
            let should_set = match mapping.get(name) { None | Some(TType::Never) => true, Some(prev) => is_assignable(prev, arg, env) };
            if should_set { mapping.insert(name.clone(), arg.clone()); }
        }
        (TType::List(pe), TType::List(ae)) | (TType::Set(pe), TType::Set(ae))
        | (TType::Iterable(pe), TType::Iterable(ae)) | (TType::Iterator(pe), TType::Iterator(ae))
        | (TType::Awaitable(pe), TType::Awaitable(ae)) | (TType::Type(pe), TType::Type(ae)) => unify_tv(pe, ae, mapping, env),
        (TType::Dict(pk, pv), TType::Dict(ak, av)) => { unify_tv(pk, ak, mapping, env); unify_tv(pv, av, mapping, env); }
        (TType::Tuple { elems: pe, .. }, TType::Tuple { elems: ae, .. }) if pe.len() == ae.len() =>
        {
            for (p, a) in pe.iter().zip(ae.iter()) { unify_tv(p, a, mapping, env); }
        }
        _ => {}
    }
}
