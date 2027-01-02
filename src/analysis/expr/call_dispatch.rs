//! Class constructor and instance `__call__` dispatch helpers.

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::call_args::check_func_args;
use crate::analysis::expr::check::check_expr;
use crate::analysis::type_subst::{collect_class_bundle, collect_class_members, find_private_owner};
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::query::flatten_union;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FuncType, TType};

pub(super) fn check_instance_call(
    inst_t: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    if let TType::Class(_) = inst_t
    {
        if let Some((ow_id, ow_name)) = find_private_owner(inst_t, "__call__", &ctx.type_env)
        {
            if ctx.in_class.as_deref() != Some(ow_id.as_str())
            {
                ctx.expr_error(call, "TY211", format!("Member '__call__' is private to class '{ow_name}'"));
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
    TType::Never
}

pub(super) fn check_class_call(
    cls: &ClassType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)],
    ctx: &mut CheckContext, expected: Option<&TType>, is_direct: bool,
) -> TType
{
    let cls_t = TType::Class(cls.clone());
    if is_direct
    {
        let unimpl = crate::types::_union_base::unimplemented_abstract_methods(cls, &ctx.type_env);
        if !unimpl.is_empty()
        {
            let names: Vec<String> = unimpl.into_iter().collect();
            ctx.expr_error(call, "TY204", format!("Cannot instantiate abstract class '{}' with unimplemented abstract method(s): {}", cls.name, names.join(", ")));
        }
    }
    if let Some((ow_id, ow_name)) = find_private_owner(&cls_t, "__init__", &ctx.type_env)
    {
        if ctx.in_class.as_deref() != Some(ow_id.as_str())
        {
            ctx.expr_error(call, "TY211", format!("Member '__init__' is private to class '{ow_name}'"));
        }
    }
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(cls, &ctx.type_env)
    {
        let mark = ctx.diagnostics.len();
        let saved_flow = ctx.flow.clone();
        for (idx, v) in vars.iter().enumerate()
        {
            if idx > 0 { ctx.flow = saved_flow.clone(); }
            check_single_class_init(v, &TType::Class(v.clone()), call, args, keywords, ctx);
        }
        crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx);
        return finalize_class_type_args(cls_t, cls, expected, &ctx.type_env);
    }
    let ret_t = check_single_class_init(cls, &cls_t, call, args, keywords, ctx);
    finalize_class_type_args(ret_t, cls, expected, &ctx.type_env)
}

fn check_single_class_init(
    cls: &ClassType, cls_t: &TType, call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext,
) -> TType
{
    let (_, methods) = collect_class_members(cls_t, &ctx.type_env);
    if let Some(init) = methods.get("__init__")
    {
        let stripped = strip_self_for(init, cls.static_methods.contains("__init__"));
        let init_fn = FuncType { params: stripped.params, ret: Box::new(cls_t.clone()), type_params: cls.type_params.clone(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: init.overloads.iter().map(|o| { let s = strip_self_for(o, cls.static_methods.contains("__init__")); let mut tps = cls.type_params.clone(); for t in &s.type_params { if !tps.contains(t) { tps.push(t.clone()); } } let mut bds = cls.tp_bounds.clone(); for b in &s.tp_bounds { if !bds.iter().any(|x| x.0 == b.0) { bds.push(b.clone()); } } FuncType { params: s.params, ret: Box::new(cls_t.clone()), type_params: tps, is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: s.param_spec, tp_bounds: bds } }).collect(), param_spec: init.param_spec.clone(), tp_bounds: cls.tp_bounds.clone() };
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
        cls_t.clone()
    }
}

fn finalize_class_type_args(ret_t: TType, cls: &ClassType, expected: Option<&TType>, env: &TypeEnv) -> TType
{
    let TType::Class(mut rc) = ret_t else { return ret_t; };
    if rc.type_params.is_empty() { return TType::Class(rc); }
    let exp_args = expected.and_then(|e|
    {
        flatten_union(&resolve_type(e, env)).into_iter().find_map(|m| match resolve_type(&m, env)
        {
            TType::Class(ec) if ec.def_id == cls.def_id && ec.type_args.len() == cls.type_params.len() => Some(ec.type_args),
            _ => None,
        })
    });
    rc.type_args = exp_args.unwrap_or_else(||
    {
        if rc.tp_defaults.len() == rc.type_params.len() && rc.tp_defaults.iter().all(Option::is_some)
        {
            rc.tp_defaults.iter().filter_map(|d| d.clone()).collect()
        }
        else { vec![TType::Unknown; rc.type_params.len()] }
    });
    rc.type_params.clear();
    TType::Class(rc)
}
