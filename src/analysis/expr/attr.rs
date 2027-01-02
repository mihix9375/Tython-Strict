//! Attribute, property, class-object, `super()`, and module member resolution (`#88`, `#91`, `#104`, `#122`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::expr::check::check_expr;
use crate::analysis::expr::methods_map::container_method;
use crate::analysis::modules::stdlib::builder::cache_info_class;
use crate::analysis::expr::ops::widen_literal;
use crate::analysis::type_subst::{
    collect_base_bundle, collect_class_bundle, find_private_owner, find_private_owner_in_bases,
    substitute_type_vars, ClassBundle,
};
use crate::syntax::ast::Expr;
use crate::types::format::format_type;
use crate::types::struct_sub::strip_self_for;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{make_union, FuncType, PropertySpec, TType};

fn unfold_self_ref(ty: TType, recv: &TType, cls_name: &str) -> TType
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
    crate::types::unfold::unfold_self_type(&ty, &mapped, cls_name)
}

/// Resolve attribute or method access on a non-`None`, non-`unknown` `TType`.
pub fn resolve_attribute(obj_t: &TType, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let res = resolve_type(obj_t, &ctx.type_env);
    match &res
    {
        TType::Never | TType::Error => res,
        TType::TypeVar { bound: Some(b), .. } => resolve_attribute(b, attr, err_node, ctx),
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
            ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(&res))); TType::Never
        }
    }
}

/// Type-check `super()` and `super(Cls, self)` calls (`#17`, `#104`).
pub(crate) fn check_super_call(call: &Expr, args: &[Expr], keywords: &[(Option<String>, Expr)], ctx: &mut CheckContext) -> TType
{
    let Some(cur_cls) = ctx.in_class.clone() else { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "super() can only be used inside a class method"); return TType::Never; };
    if args.is_empty() && (ctx.in_staticmethod || ctx.in_lambda) { ctx.expr_error(call, "TY204", format!("0-arg super() cannot be used inside {}", if ctx.in_lambda { "a lambda" } else { "a @staticmethod" })); return TType::Super(cur_cls); }
    if !keywords.is_empty() || (!args.is_empty() && args.len() != 2) { for a in args { check_expr(a, ctx, None); } ctx.expr_error(call, "TY204", "super() takes 0 or 2 positional arguments"); return TType::Super(cur_cls); }
    if args.len() == 2
    {
        let c_t = resolve_type(&check_expr(&args[0], ctx, None), &ctx.type_env); check_expr(&args[1], ctx, None);
        if let TType::Type(inner) = c_t { if let TType::Class(c) = resolve_type(&inner, &ctx.type_env) { return TType::Super(c.def_id); } }
        ctx.expr_error(&args[0], "TY204", "super() first argument must be a class");
    }
    TType::Super(cur_cls)
}

fn lru_wrapper_attr(attr: &str, res: &TType, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let ret = match attr { "cache_clear" => TType::none(), "cache_info" => cache_info_class(), "cache_parameters" => TType::Dict(Box::new(TType::str()), Box::new(TType::Unknown)), _ => { ctx.expr_error(err_node, "TY204", format!("Type '{}' has no attribute '{attr}'", format_type(res))); return TType::Never; } };
    TType::Func(FuncType::simple(Vec::new(), ret))
}

fn check_priv(owner: Option<(String, String)>, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> bool
{
    if let Some((ow_id, ow_name)) = owner { if ctx.in_class.as_deref() != Some(ow_id.as_str()) { ctx.expr_error(err_node, "TY211", format!("Member '{attr}' is private to class '{ow_name}'")); return true; } }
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
    let TType::Class(c) = &inner_res else { ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", format_type(&inner_res))); return TType::Never; };
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, &ctx.type_env)
    {
        let mark = ctx.diagnostics.len();
        let res = make_union(vars.into_iter().map(|v| resolve_class_obj_attr(&TType::Class(v), attr, err_node, ctx)).collect());
        crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); return res;
    }
    if c.enum_members.is_some() && attr == "__members__" { return TType::Mapping(Box::new((TType::str(), inner_res.clone()))); }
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
            return unfold_self_ref(ty, &TType::Class(gen_c), &c.name);
        }
        return unfold_self_ref(ty, &inner_res, &c.name);
    }
    ctx.expr_error(err_node, "TY204", format!("Type 'type[{}]' has no attribute '{attr}'", c.name));
    TType::Never
}

fn resolve_nominal_attr(res: &TType, name: &str, cls: Option<&crate::types::typesys::ClassType>, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    if let Some(c) = cls { if let Some(vars) = crate::types::_union_base::expand_union_base_classes(c, &ctx.type_env) { let mark = ctx.diagnostics.len(); let out = make_union(vars.iter().map(|v| resolve_nominal_attr(&TType::Class(v.clone()), name, Some(v), attr, err_node, ctx)).collect()); crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); return out; } }
    if cls.is_some() && check_priv(find_private_owner(res, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    let bundle = collect_class_bundle(res, &ctx.type_env);
    if bundle.properties.contains_key(attr) { crate::analysis::dep_order::check_member_order(res, attr, err_node.span, ctx); crate::analysis::effects::invalidate_member(res, attr, ctx); }
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, false) { return if let Some(c) = cls { unfold_self_ref(ty, res, &c.name) } else { ty }; }
    if let Some(c) = cls { for bt in &c.base_types { if let Some(m) = container_method(&widen_literal(&resolve_type(bt, &ctx.type_env)), attr) { return m; } } }
    ctx.expr_error(err_node, "TY204", format!("Type '{name}' has no attribute '{attr}'"));
    TType::Never
}

fn resolve_super_attr(cls_id: &str, attr: &str, err_node: &Expr, ctx: &mut CheckContext) -> TType
{
    let cls_disp = crate::types::display_type_ref(cls_id);
    let Some(TType::Class(c)) = ctx.type_env.get(cls_id).cloned() else
    {
        ctx.expr_error(err_node, "TY204", format!("Unknown class '{cls_disp}' in super()"));
        return TType::Never;
    };
    if let Some(vars) = crate::types::_union_base::expand_union_base_classes(&c, &ctx.type_env)
    {
        let mark = ctx.diagnostics.len(); let mut out = Vec::new();
        for v in &vars { let b = collect_base_bundle(v, &ctx.type_env); if let Some(ty) = lookup_bundle_attr(&b, attr, false) { out.push(ty); } else if attr == "__init__" { out.push(TType::Func(FuncType::simple(Vec::new(), TType::none()))); } else { ctx.expr_error(err_node, "TY204", format!("'super[{cls_disp}]' has no attribute '{attr}'")); out.push(TType::Never); } }
        crate::analysis::stmt::assign_union::dedup_diags_since(mark, ctx); return make_union(out);
    }
    if check_priv(find_private_owner_in_bases(&c, attr, &ctx.type_env), attr, err_node, ctx) { return TType::Never; }
    if let Some(bc) = crate::types::mro::c3_mro_nodes(&TType::Class(c.clone()), &ctx.type_env, false).into_iter().find_map(|n| match n { TType::Class(bc) if bc.methods.iter().any(|(m, _)| m == attr) || bc.properties.iter().any(|p| p.name == attr) => Some(bc), _ => None })
    {
        if bc.abstract_stub_methods.contains(attr) { ctx.expr_error(err_node, "TY204", format!("Cannot call unimplemented abstract method '{attr}' via super()")); }
    }
    let bundle = collect_base_bundle(&c, &ctx.type_env);
    if let Some(ty) = lookup_bundle_attr(&bundle, attr, false) { return ty; }
    if attr == "__init__" { return TType::Func(FuncType::simple(Vec::new(), TType::none())); }
    ctx.expr_error(err_node, "TY204", format!("'super[{cls_disp}]' has no attribute '{attr}'"));
    TType::Never
}

/// Inspect a `ClassType` (or union/C3 hierarchy) for `is_frozen` and `@property` descriptor.
pub(crate) fn inspect_class_attr(ty: &TType, attr: &str, env: &TypeEnv, _seen: &mut BTreeSet<String>) -> (bool, Option<(String, String, PropertySpec)>)
{
    let res = resolve_type(ty, env);
    if let TType::Union(ms) = res
    {
        let (mut frozen, mut prop) = (false, None);
        for m in &ms { let (f, p) = inspect_class_attr(m, attr, env, _seen); frozen |= f; if prop.is_none() { prop = p; } }
        return (frozen, prop);
    }
    let mro = crate::types::mro::c3_mro_nodes(&res, env, true);
    let frozen = mro.iter().any(|n| matches!(n, TType::Class(c) if c.is_frozen));
    let prop = mro.into_iter().find_map(|n|
    {
        let TType::Class(c) = n else { return None; };
        c.properties.into_iter().find(|p| p.name == attr).map(|p| (c.def_id, c.name, p))
    });
    (frozen, prop)
}
