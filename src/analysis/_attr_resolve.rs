//! Attribute and method resolution on nominal, module, and container types.

use crate::analysis::_container_methods::container_method;
use crate::analysis::_ops_check::widen_literal;
use crate::analysis::builtins::strip_self;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::type_subst::{collect_class_members, find_private_owner};
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::subtyping::resolve_type;
use crate::types::typesys::{make_union, TType};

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
        TType::Class(c) => resolve_nominal_attr(&res, &c.name, true, attr, err_node, ctx),
        TType::Interface(i) => resolve_nominal_attr(&res, &i.name, false, attr, err_node, ctx),
        _ =>
        {
            if let Some(method) = container_method(&widen_literal(&res), attr) { return method; }
            ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(&res)));
            TType::Unknown
        }
    }
}

fn resolve_nominal_attr(
    res: &TType,
    name: &str,
    is_class: bool,
    attr: &str,
    err_node: &Expr,
    ctx: &mut CheckContext,
) -> TType
{
    if is_class
    {
        if let Some(owner) = find_private_owner(res, attr, &ctx.type_env)
        {
            if ctx.in_class.as_deref() != Some(owner.as_str())
            {
                ctx.expr_error(err_node, "TY211", format!("Member '{attr}' is private to class '{owner}'"));
                return TType::Never;
            }
        }
    }
    let (attrs, methods) = collect_class_members(res, &ctx.type_env);
    if let Some(f) = attrs.get(attr)
    {
        return if f.required { f.ty.clone() } else { make_union(vec![f.ty.clone(), TType::none()]) };
    }
    if let Some(m) = methods.get(attr) { return TType::Func(strip_self(m)); }
    ctx.expr_error(err_node, "TY204", format!("Type '{name}' has no attribute '{attr}'"));
    TType::Unknown
}
