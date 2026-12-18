//! Call, constructor, and generic function invocation checking for Tython.

use std::collections::{HashMap, HashSet};

use crate::analysis::_builtin_calls::{check_dict_get, check_special_builtin};
use crate::analysis::builtins::{is_possibly_none, strip_self, FORBIDDEN_CALLS};
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{collect_class_members, substitute_type_vars};
use crate::syntax::ast::{Expr, ExprKind};
use crate::types::format::format_type;
use crate::types::subtyping::{is_assignable, resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FuncType, TType};

/// Type-check a function, method, builtin, or class constructor call.
pub(crate) fn check_call_expr(
    call: &Expr,
    func: &Expr,
    args: &[Expr],
    keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext,
    expected: Option<&TType>,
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
    if matches!(callee_t, TType::Never) { return TType::Never; }
    if matches!(callee_t, TType::Unknown)
    {
        ctx.expr_error(call, "TY205", "Cannot call value of type 'unknown' without narrowing");
        return TType::Never;
    }
    if is_possibly_none(&callee_t)
    {
        ctx.expr_error(call, "TY206", format!("Cannot call possibly None value of type '{}'", format_type(&callee_t)));
        return TType::Never;
    }
    match &callee_t
    {
        TType::Class(cls) => check_class_call(cls, call, args, keywords, ctx),
        TType::Func(fn_t) => check_func_args(fn_t, call, args, keywords, ctx),
        _ =>
        {
            ctx.expr_error(call, "TY204", format!("Type '{}' is not callable", format_type(&callee_t)));
            TType::Unknown
        }
    }
}

fn check_class_call(
    cls: &ClassType,
    call: &Expr,
    args: &[Expr],
    keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext,
) -> TType
{
    if cls.private_methods.contains("__init__") && ctx.in_class.as_deref() != Some(cls.name.as_str())
    {
        ctx.expr_error(call, "TY211", format!("Member '__init__' is private to class '{}'", cls.name));
    }
    let cls_t = TType::Class(cls.clone());
    let (_, methods) = collect_class_members(&cls_t, &ctx.type_env);
    if let Some(init) = methods.get("__init__")
    {
        let stripped = strip_self(init);
        let init_fn = FuncType { params: stripped.params, ret: Box::new(cls_t), type_params: cls.type_params.clone() };
        return check_func_args(&init_fn, call, args, keywords, ctx);
    }
    if let Some(dc_params) = ctx.dataclass_params.get(&cls.name).cloned()
    {
        let dc_fn = FuncType { params: dc_params, ret: Box::new(cls_t), type_params: cls.type_params.clone() };
        return check_func_args(&dc_fn, call, args, keywords, ctx);
    }
    if !args.is_empty() || !keywords.is_empty()
    {
        ctx.expr_error(call, "TY204", format!("{}() takes no arguments", cls.name));
    }
    cls_t
}

fn check_func_args(
    fn_t: &FuncType,
    call: &Expr,
    args: &[Expr],
    keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext,
) -> TType
{
    if fn_t.params.len() == 1 && fn_t.params[0].name.starts_with('*')
    {
        for a in args { check_expr(a, ctx, None); }
        for (_, kv) in keywords { check_expr(kv, ctx, None); }
        return (*fn_t.ret).clone();
    }
    let mut mapping: HashMap<String, TType> = HashMap::new();
    let has_tv = !fn_t.type_params.is_empty();
    if args.len() > fn_t.params.len()
    {
        ctx.expr_error(call, "TY204", format!("Expected at most {} args, got {}", fn_t.params.len(), args.len()));
    }
    let mut bound: HashSet<usize> = HashSet::new();
    for (idx, arg) in args.iter().enumerate()
    {
        if idx >= fn_t.params.len() { check_expr(arg, ctx, None); continue; }
        bound.insert(idx);
        check_single_arg(arg, &fn_t.params[idx].ty, ctx, &mut mapping, has_tv);
    }
    let name_to_idx: HashMap<&str, usize> = fn_t.params.iter().enumerate().map(|(i, p)| (p.name.as_str(), i)).collect();
    for (kw_name, kw_val) in keywords
    {
        let Some(k) = kw_name.as_deref().filter(|k| name_to_idx.contains_key(k)) else
        {
            check_expr(kw_val, ctx, None);
            ctx.expr_error(kw_val, "TY204", format!("Unexpected keyword argument '{kw_name:?}'"));
            continue;
        };
        let idx = name_to_idx[k];
        if !bound.insert(idx)
        {
            ctx.expr_error(kw_val, "TY204", format!("Multiple values for argument '{k}'"));
        }
        check_single_arg(kw_val, &fn_t.params[idx].ty, ctx, &mut mapping, has_tv);
    }
    for (idx, p) in fn_t.params.iter().enumerate()
    {
        if !bound.contains(&idx) && !p.has_default && !p.name.starts_with('*')
        {
            ctx.expr_error(call, "TY204", format!("Missing required argument '{}'", p.name));
        }
    }
    if mapping.is_empty() { (*fn_t.ret).clone() } else { substitute_type_vars(&fn_t.ret, &mapping) }
}

fn check_single_arg(
    arg: &Expr,
    param_t: &TType,
    ctx: &mut CheckContext,
    mapping: &mut HashMap<String, TType>,
    infer_tv: bool,
)
{
    let mut exp = if mapping.is_empty() { param_t.clone() } else { substitute_type_vars(param_t, mapping) };
    let arg_t = check_expr(arg, ctx, Some(&exp));
    if infer_tv
    {
        unify_tv(param_t, &arg_t, mapping, &ctx.type_env);
        exp = substitute_type_vars(param_t, mapping);
    }
    if !is_assignable(&arg_t, &exp, &ctx.type_env)
    {
        ctx.expr_error(
            arg, "TY204",
            format!("Argument type '{}' incompatible with '{}'", format_type(&arg_t), format_type(&exp)),
        );
    }
}

fn unify_tv(pat: &TType, arg: &TType, mapping: &mut HashMap<String, TType>, env: &TypeEnv)
{
    match (pat, arg)
    {
        (TType::TypeVar { name, .. }, _) =>
        {
            let should_set = match mapping.get(name)
            {
                None | Some(TType::Never) => true,
                Some(prev) => is_assignable(prev, arg, env),
            };
            if should_set { mapping.insert(name.clone(), arg.clone()); }
        }
        (TType::List(pe), TType::List(ae)) | (TType::Set(pe), TType::Set(ae)) => unify_tv(pe, ae, mapping, env),
        (TType::Dict(pk, pv), TType::Dict(ak, av)) => { unify_tv(pk, ak, mapping, env); unify_tv(pv, av, mapping, env); }
        (TType::Tuple { elems: pe, .. }, TType::Tuple { elems: ae, .. }) if pe.len() == ae.len() =>
        {
            for (p, a) in pe.iter().zip(ae.iter()) { unify_tv(p, a, mapping, env); }
        }
        _ => {}
    }
}
