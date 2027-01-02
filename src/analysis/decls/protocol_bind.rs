//! `typing.Protocol` lowering (`#295`), class keyword validation (`#303`), and class-body const inference.

use std::collections::{BTreeSet, HashMap};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::decls::base_bind::expr_to_type_node;
use crate::analysis::decls::overload_bind::resolve_tp_specs;
use crate::analysis::decls::sig::{has_dec_name, map_param_kind};
use crate::analysis::expr::check::check_expr;
use crate::analysis::modules::pyi::types::{expr_chain, strip_typing_prefix};
use crate::analysis::type_resolve::resolve_type_node;
use crate::diagnostics::Diagnostic;
use crate::syntax::ast::{Expr, ExprKind, InterfaceField, Stmt, StmtKind, SubscriptSlice};
use crate::syntax::TypeParamSpec;
use crate::types::format::format_type;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{FieldSpec, FuncType, InterfaceType, ParamType, TType};

fn base_head(expr: &Expr) -> String
{
    let raw = match &expr.kind { ExprKind::Subscript { value, .. } => expr_chain(value).unwrap_or_default(), _ => expr_chain(expr).unwrap_or_default() };
    strip_typing_prefix(&raw).to_string()
}

/// Return `true` if `bases` explicitly lists `Protocol` (Python semantics: subclassing a `Protocol`
/// without `Protocol` in bases creates a concrete class, not another `Protocol`).
pub(crate) fn is_protocol_base(bases: &[Expr], _env: &TypeEnv) -> bool
{
    bases.iter().any(|b| base_head(b) == "Protocol")
}

fn extract_proto_generic_tps(bases: &[Expr]) -> Vec<String>
{
    let mut out = Vec::new();
    for b in bases
    {
        let ExprKind::Subscript { value, slice } = &b.kind else { continue; };
        if !matches!(base_head(value).as_str(), "Protocol" | "Generic") { continue; }
        if let SubscriptSlice::Index(idx) = slice.as_ref()
        {
            match &idx.kind
            {
                ExprKind::Name(n) => if !out.contains(n) { out.push(n.clone()); },
                ExprKind::Tuple(vs) => for v in vs { if let ExprKind::Name(n) = &v.kind { if !out.contains(n) { out.push(n.clone()); } } },
                _ => {}
            }
        }
    }
    out
}

/// Lower `class G(Protocol): ...` (including generic `Protocol[T]` and `Protocol` inheritance) to `TType::Interface`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_protocol_interface(
    name: &str, tp_list: &[String], tp_specs: &[TypeParamSpec], bases: &[Expr],
    fields: &[InterfaceField], methods: &[Stmt], body: &[Stmt],
    env: &TypeEnv, diags: &mut Vec<Diagnostic>, filename: &str,
) -> TType
{
    let eff_tp = if !tp_list.is_empty() { tp_list.to_vec() } else { extract_proto_generic_tps(bases) };
    let tp_set: BTreeSet<String> = eff_tp.iter().cloned().collect();
    let (tp_bounds, tp_defaults, local_vars) = resolve_tp_specs(tp_specs, env, diags, filename, &BTreeSet::new());
    let mut p_env = env.clone();
    for (k, v) in local_vars { p_env.insert(k, v); }
    p_env.insert("Self".into(), TType::TypeRef("__Self__".into()));
    let mut attrs = Vec::new();
    let mut res_methods = Vec::new();
    for b in bases
    {
        let h = base_head(b);
        if let Some(TType::Interface(pi)) = env.get(&h).map(|t| resolve_type(t, env))
        {
            for a in pi.attrs { if !attrs.iter().any(|x: &FieldSpec| x.name == a.name) { attrs.push(a); } }
            for m in pi.methods { if !res_methods.iter().any(|x: &(String, FuncType)| x.0 == m.0) { res_methods.push(m); } }
        }
    }
    let has_def: BTreeSet<&str> = body.iter().filter_map(|s| match &s.kind { StmtKind::VarDecl { name: vn, value: Some(_), .. } => Some(vn.as_str()), _ => None }).collect();
    for f in fields
    {
        let ty = resolve_type_node(&f.type_ann, &p_env, diags, filename, &tp_set, None);
        let fs = FieldSpec::with_default(f.name.clone(), ty, !f.optional, f.is_private, f.optional || has_def.contains(f.name.as_str()));
        if let Some(slot) = attrs.iter_mut().find(|a| a.name == f.name) { *slot = fs; } else { attrs.push(fs); }
    }
    for m in methods
    {
        let StmtKind::FuncDef { name: mn, type_params: mtp, params, ret, decorators: md, is_async, .. } = &m.kind else { continue; };
        let is_st = has_dec_name(md, "staticmethod");
        let is_cl = has_dec_name(md, "classmethod");
        let mut full_tp = tp_set.clone();
        full_tp.extend(mtp.iter().cloned());
        let ps: Vec<ParamType> = params.iter().enumerate().map(|(i, p)|
        {
            let pt = if i == 0 && !is_st && matches!(p.name.as_str(), "self" | "cls") && p.type_ann.is_none()
            {
                let st = TType::TypeRef("__Self__".into());
                if is_cl { TType::Type(Box::new(st)) } else { st }
            }
            else if let Some(ann) = &p.type_ann { resolve_type_node(ann, &p_env, diags, filename, &full_tp, None) }
            else { TType::Unknown };
            ParamType::with_kind(p.name.clone(), pt, p.default.is_some(), map_param_kind(p.kind))
        }).collect();
        let rt = ret.as_ref().map_or(TType::Unknown, |r| resolve_type_node(r, &p_env, diags, filename, &full_tp, None));
        let ft = FuncType { params: ps, ret: Box::new(rt), type_params: mtp.clone(), is_async: *is_async, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() };
        if has_dec_name(md, "property") { attrs.push(FieldSpec::with_default(mn.clone(), (*ft.ret).clone(), true, false, false)); continue; }
        if let Some(slot) = res_methods.iter_mut().find(|(k, _)| k == mn) { *slot = (mn.clone(), ft); } else { res_methods.push((mn.clone(), ft)); }
    }
    TType::Interface(InterfaceType { name: name.to_string(), attrs, methods: res_methods, type_params: eff_tp, tp_defaults, tp_bounds })
}

/// Infer static type of an unannotated class-body `const K = ...` assignment (`#303`).
pub(crate) fn infer_class_const_type(expr: &Expr, env: &TypeEnv) -> TType
{
    match &expr.kind
    {
        ExprKind::Bool(_) => TType::bool(),
        ExprKind::Int(_) => TType::int(),
        ExprKind::Float(_) => TType::float(),
        ExprKind::Complex(_) => TType::complex(),
        ExprKind::Str(_) | ExprKind::RawPyStr(_) => TType::str(),
        ExprKind::Bytes(_) => TType::bytes(),
        ExprKind::NoneLit => TType::none(),
        ExprKind::Unary { operand, .. } => infer_class_const_type(operand, env),
        ExprKind::Name(n) => env.get(n).cloned().unwrap_or(TType::Unknown),
        _ => if let Some(tn) = expr_to_type_node(expr) { let mut ig = Vec::new(); resolve_type_node(&tn, env, &mut ig, "<cls>", &BTreeSet::new(), None) } else { TType::Unknown },
    }
}

/// Validate class header keyword arguments (`metaclass=...`, `__init_subclass__` kwargs, duplicates) (`#303`).
pub(crate) fn check_class_keywords(stmt: &Stmt, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { name, bases, keywords, .. } = &stmt.kind else { return; };
    if keywords.is_empty() { return; }
    if crate::analysis::decls::namedtuple::is_typeddict_base(bases, &ctx.type_env) { return; }
    let mut seen = HashMap::new();
    let mut sub_kws = Vec::new();
    for (kw_opt, val) in keywords
    {
        let vt = check_expr(val, ctx, None);
        let Some(k) = kw_opt.as_deref() else { continue; };
        if seen.insert(k, ()).is_some() { ctx.expr_error(val, "TY204", format!("Duplicate class keyword argument '{k}'")); continue; }
        if k == "metaclass"
        {
            let rv = resolve_type(&vt, &ctx.type_env);
            if !matches!(rv, TType::Type(_) | TType::Func(_) | TType::Unknown | TType::Error | TType::Never)
            {
                ctx.expr_error(val, "TY204", format!("metaclass must be a type or callable, got '{}'", format_type(&rv)));
            }
            continue;
        }
        sub_kws.push((k, val, vt));
    }
    if sub_kws.is_empty() { return; }
    let init_sub = bases.iter().find_map(|b|
    {
        let h = base_head(b);
        let TType::Class(bc) = resolve_type(ctx.type_env.get(&h)?, &ctx.type_env) else { return None; };
        let bundle = crate::analysis::type_subst::collect_class_bundle(&TType::Class(bc), &ctx.type_env);
        bundle.methods.get("__init_subclass__").map(|f| crate::types::struct_sub::strip_self_for(f, false))
    });
    let Some(f) = init_sub else
    {
        for (k, val, _) in sub_kws { ctx.expr_error(val, "TY204", format!("Class '{name}' received unexpected keyword argument '{k}'")); }
        return;
    };
    let has_kwargs = f.params.iter().any(|p| p.kind == crate::types::typesys::ParamKind::KwArgs);
    for (k, val, vt) in sub_kws
    {
        if let Some(p) = f.params.iter().find(|p| p.name == k && !matches!(p.kind, crate::types::typesys::ParamKind::PosOnly))
        {
            if !crate::types::subtyping::is_assignable(&vt, &p.ty, &ctx.type_env)
            {
                ctx.expr_error(val, "TY204", format!("__init_subclass__ keyword '{k}' expects '{}', got '{}'", format_type(&p.ty), format_type(&vt)));
            }
        }
        else if !has_kwargs
        {
            ctx.expr_error(val, "TY204", format!("__init_subclass__ does not accept keyword argument '{k}'"));
        }
    }
}
