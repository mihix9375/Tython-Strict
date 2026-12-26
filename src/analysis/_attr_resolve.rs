//! Attribute, property, class-object, `super()`, and module member resolution (`#88`, `#91`, `#104`, `#122`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::_container_methods::container_method;
use crate::analysis::_ops_check::widen_literal;
use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr_check::check_expr;
use crate::analysis::type_subst::{
    collect_base_bundle, collect_class_bundle, find_private_owner, find_private_owner_in_bases,
    substitute_type_vars, ClassBundle,
};
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FuncType, PropertySpec, TType};

/// Replace unresolved self `TypeRef(cls.name)` inside returned method types (`#88`, `#91`).
fn unfold_self_ref(ty: TType, recv: &TType, cls_name: &str, cls_t: &crate::types::typesys::ClassType) -> TType
{
    let mut mapped = recv.clone();
    if let TType::Class(rc) = &recv
    {
        if !rc.type_params.is_empty() && !rc.type_args.is_empty()
        {
            let m: HashMap<String, TType> = rc.type_params.iter().cloned().zip(rc.type_args.iter().cloned()).collect();
            mapped = substitute_type_vars(&mapped, &m);
        }
    }
    let _ = cls_t;
    match ty
    {
        TType::Func(mut f) => { if matches!(f.ret.as_ref(), TType::TypeRef(r) if r == cls_name) { f.ret = Box::new(mapped); } TType::Func(f) }
        other => other,
    }
}

/// Resolve attribute or method access on a non-`None`, non-`unknown` `TType`.
pub fn resolve_attribute(obj_t: &TType, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = resolve_type(obj_t, &ctx.type_env);
    match &res
    {
        TType::Union(members) => make_union(members.iter().map(|m| resolve_attribute(m, attr, err_node, ctx)).collect()),
        TType::Module(m) =>
        {
            if m.private_names.contains(attr) { ctx.expr_error(err_node, "TY211", format!("Symbol '{attr}' is private to module '{}'", m.name)); return TType::Never; }
            if let Some((_, ty)) = m.members.iter().find(|(k, _)| k == attr) { return ty.clone(); }
            if matches!(attr, "__name__" | "__file__") { return TType::str(); }
            if matches!(attr, "__package__" | "__doc__") { return make_union(vec![TType::str(), TType::none()]); }
            ctx.expr_error(err_node, "TY204", format!("Module '{}' has no exported member '{attr}'", m.name)); TType::Never
        }
        TType::Type(inner) => resolve_class_obj_attr(inner, attr, err_node, ctx),
        TType::Class(c) => resolve_nominal_attr(&res, &c.name, Some(c), attr, err_node, ctx),
        TType::Interface(i) => resolve_nominal_attr(&res, &i.name, None, attr, err_node, ctx),
        TType::Super(cls_name) => resolve_super_attr(cls_name, attr, err_node, ctx),
        TType::Func(f) if f.is_lru_wrapped => lru_wrapper_attr(attr, &res, err_node, ctx),
        _ =>
        {
            if let Some(method) = container_method(&widen_literal(&res), attr) { return method; }
            ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(&res))); TType::Unknown
        }
    }
}

/// Type-check `super()` and `super(Cls, self)` calls (`#17`, `#104`).
pub(crate) fn check_super_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let Some(cur_cls) = ctx.in_class.clone() else { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "super() can only be used inside a class method"); return TType::Unknown; };
    if args.is_empty() && (ctx.in_staticmethod || ctx.in_lambda) { ctx.expr_error(call, "TY204", format!("0-arg super() cannot be used inside {}", if ctx.in_lambda { "a lambda" } else { "a @staticmethod" })); return TType::Super(cur_cls); }
    if !keywords.is_empty() || (!args.is_empty() && args.len() != 2) { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "super() takes 0 or 2 positional arguments"); return TType::Super(cur_cls); }
    if args.len() == 2
    {
        let c_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env); check_expr(&args[1], ctx, None);
        if let TType::Type(inner) = c_t { if let TType::Class(c) = resolve_type(&inner, &ctx.type_env) { return TType::Super(c.name); } }
        ctx.expr_error(&args[0], "TY204", "super() first argument must be a class");
    }
    TType::Super(cur_cls)
}

fn lru_wrapper_attr(attr: &str, res: &TType, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let ret = match attr { "cache_clear" => TType::none(), "cache_info" => crate::analysis::_stdlib_stubs_io::cache_info_class(), "cache_parameters" => TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown)), _ => { ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(res))); return TType::Unknown; } };
    TType::Func(FuncType { params: Vec::new(), ret: Box::new(ret), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() })
}

fn check_priv(owner: Option<String>, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> bool
{
    if let Some(ow) = owner { if ctx.in_class.as_deref() != Some(ow.as_str()) { ctx.expr_error(err_node, "TY211", format!("Member '{attr}' is private to class '{ow}'")); return true; } }
    false
}

fn lookup_bundle_attr(b: &ClassBundle, attr: &str, on_class_obj: bool) -> Option<TType>
{
    if let Some(p) = b.properties.get(attr) { return Some(p.ty.clone()); }
    if let Some(f) = b.attrs.get(attr)
    {
        if !f.dc_init_only { return Some(if f.required { f.ty.clone() } else { make_union(vec![f.ty.clone(), TType::none()]) }); }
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
    if matches!(attr, "__name__" | "__qualname__" | "__module__") { return TType::str(); }
    let inner_res = resolve_type(inner, &ctx.type_env);
    let TType::Class(c) = &inner_res else
    {
        ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", format_type(&inner_res)));
        return TType::Unknown;
    };
    if check_priv(find_private_owner(&inner_res, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_class_bundle(&inner_res, &ctx.type_env);
    if let Some(mut ty) = lookup_bundle_attr(&bundle, attr, true)
    {
        if (bundle.class_methods.contains(attr) || bundle.static_methods.contains(attr)) && !c.type_params.is_empty() && c.type_args.is_empty()
        {
            let mut gen_c = c.clone();
            gen_c.type_args = c.type_params.iter().map(|tp| TType::TypeVar { name: tp.clone(), bound: None }).collect();
            gen_c.type_params.clear();
            if let TType::Func(ref mut f) = ty
            {
                for tp in c.type_params.iter().rev() { if !f.type_params.contains(tp) { f.type_params.insert(0, tp.clone()); } }
            }
            return unfold_self_ref(ty, &TType::Class(gen_c), &c.name, c);
        }
        return unfold_self_ref(ty, &inner_res, &c.name, c);
    }
    ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", c.name));
    TType::Unknown
}

fn resolve_nominal_attr(res: &TType, name: &str, cls: Option<&crate::types::typesys::ClassType>, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    if cls.is_some() && check_priv(find_private_owner(res, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_class_bundle(res, &ctx.type_env);
    if bundle.properties.contains_key(attr) { crate::analysis::_order_check::check_member_order(res, attr, err_node.span, ctx); crate::analysis::_call_inval_ext::invalidate_property_access(res, attr, ctx); }
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, false) { return if let Some(c) = cls { unfold_self_ref(ty, res, &c.name, c) } else { ty }; }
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
    if attr == "__init__" { return TType::Func(FuncType { params: Vec::new(), ret: Box::new(TType::none()), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new() }); }
    ctx.expr_error(err_node, "TY204", format!("'super[{cls_name}]' has no attribute '{attr}'"));
    TType::Unknown
}

/// Inspect a `ClassType` (or union/hierarchy) for `is_frozen` and `@property` descriptor.
pub(crate) fn inspect_class_attr(ty: &TType, attr: &str, env: &TypeEnv, seen: &mut BTreeSet<String>) -> (bool, Option<(String, PropertySpec)>)
{
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = res
    {
        let (mut frozen, mut prop) = (false, None);
        for m in &ms { let (f, p) = inspect_class_attr(m, attr, env, seen); frozen |= f; if prop.is_none() { prop = p; } }
        return (frozen, prop);
    }
    let TType::Class(c) = res else { return (false, None); };
    if !seen.insert(c.name.clone()) { return (false, None); }
    let mut frozen = c.is_frozen;
    if let Some(p) = c.properties.iter().find(|p| p.name == attr) { return (frozen, Some((c.name.clone(), p.clone()))); }
    for bt in &c.base_types { let (bf, bp) = inspect_class_attr(bt, attr, env, seen); frozen |= bf; if bp.is_some() { return (frozen, bp); } }
    for bn in &c.bases { let (bf, bp) = inspect_class_attr(&TType::TypeRef(bn.clone()), attr, env, seen); frozen |= bf; if bp.is_some() { return (frozen, bp); } }
    (frozen, None)
}
