//! Attribute, property, class-object, `super()`, and module member resolution.

use crate::analysis::_container_methods::container_method;
use crate::analysis::_ops_check::widen_literal;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{
    collect_base_bundle, collect_class_bundle, find_private_owner, find_private_owner_in_bases,
    ClassBundle,
};
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, FuncType, TType};

/// Resolve attribute or method access on a non-`None`, non-`unknown` `TType`.
pub fn resolve_attribute(obj_t: &TType, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = resolve_type(obj_t, &ctx.type_env);
    match &res
    {
        TType::Union(members) =>
        {
            let parts: Vec<TType> = members.iter().map(|m| resolve_attribute(m, attr, err_node, ctx)).collect();
            make_union(parts)
        }
        TType::Module(m) =>
        {
            if m.private_names.contains(attr)
            {
                ctx.expr_error(err_node, "TY211", format!("Symbol '{attr}' is private to module '{}'", m.name));
                return TType::Never;
            }
            if let Some((_, ty)) = m.members.iter().find(|(k, _)| k == attr) { return ty.clone(); }
            ctx.expr_error(err_node, "TY204", format!("Module '{}' has no exported member '{attr}'", m.name));
            TType::Never
        }
        TType::Type(inner) => resolve_class_obj_attr(inner, attr, err_node, ctx),
        TType::Class(c) => resolve_nominal_attr(&res, &c.name, true, attr, err_node, ctx),
        TType::Interface(i) => resolve_nominal_attr(&res, &i.name, false, attr, err_node, ctx),
        TType::Super(cls_name) => resolve_super_attr(cls_name, attr, err_node, ctx),
        _ =>
        {
            if let Some(method) = container_method(&widen_literal(&res), attr) { return method; }
            ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(&res)));
            TType::Unknown
        }
    }
}

/// Type-check `super()` and `super(Cls, self)` calls (`#17`).
pub(crate) fn check_super_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let Some(cur_cls) = ctx.in_class.clone() else
    {
        for a in args { check_expr(a, ctx, None); }
        ctx.expr_error(call, "TY204", "super() can only be used inside a class method");
        return TType::Unknown;
    };
    if !keywords.is_empty() || (!args.is_empty() && args.len() != 2)
    {
        for a in args { check_expr(a, ctx, None); }
        ctx.expr_error(call, "TY204", "super() takes 0 or 2 positional arguments");
        return TType::Super(cur_cls);
    }
    if args.len() == 2
    {
        let c_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env);
        check_expr(&args[1], ctx, None);
        if let TType::Type(inner) = c_t { if let TType::Class(c) = resolve_type(&inner, &ctx.type_env) { return TType::Super(c.name); } }
        ctx.expr_error(&args[0], "TY204", "super() first argument must be a class");
    }
    TType::Super(cur_cls)
}

fn check_priv(owner: Option<String>, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> bool
{
    if let Some(ow) = owner
    {
        if ctx.in_class.as_deref() != Some(ow.as_str())
        {
            ctx.expr_error(err_node, "TY211", format!("Member '{attr}' is private to class '{ow}'"));
            return true;
        }
    }
    false
}

fn lookup_bundle_attr(b: &ClassBundle, attr: &str, on_class_obj: bool) -> Option<TType>
{
    if let Some(p) = b.properties.get(attr) { return Some(p.ty.clone()); }
    if let Some(f) = b.attrs.get(attr)
    {
        return Some(if f.required { f.ty.clone() } else { make_union(vec![f.ty.clone(), TType::none()]) });
    }
    if let Some(m) = b.methods.get(attr)
    {
        if on_class_obj
        {
            if b.class_methods.contains(attr) { return Some(TType::Func(strip_self_for(m, false))); }
            return Some(TType::Func(m.clone()));
        }
        return Some(TType::Func(strip_self_for(m, b.static_methods.contains(attr))));
    }
    None
}

fn resolve_class_obj_attr(inner: &TType, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let inner_res = resolve_type(inner, &ctx.type_env);
    let TType::Class(c) = &inner_res else
    {
        ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", format_type(&inner_res)));
        return TType::Unknown;
    };
    if check_priv(find_private_owner(&inner_res, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_class_bundle(&inner_res, &ctx.type_env);
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, true) { return ty; }
    ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", c.name));
    TType::Unknown
}

fn resolve_nominal_attr(res: &TType, name: &str, is_class: bool, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    if is_class && check_priv(find_private_owner(res, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_class_bundle(res, &ctx.type_env);
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, false) { return ty; }
    ctx.expr_error(err_node, "TY204", format!("Type '{name}' has no attribute '{attr}'"));
    TType::Unknown
}

fn resolve_super_attr(cls_name: &str, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let Some(TType::Class(c)) = ctx.type_env.get(cls_name).cloned() else
    {
        ctx.expr_error(err_node, "TY204", format!("Unknown class '{cls_name}' in super()"));
        return TType::Unknown;
    };
    if check_priv(find_private_owner_in_bases(&c, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_base_bundle(&c, &ctx.type_env);
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, false) { return ty; }
    if attr == "__init__"
    {
        return TType::Func(FuncType { params: Vec::new(), ret: Box::new(TType::none()), type_params: Vec::new(), is_async: false });
    }
    ctx.expr_error(err_node, "TY204", format!("'super[{cls_name}]' has no attribute '{attr}'"));
    TType::Unknown
}
