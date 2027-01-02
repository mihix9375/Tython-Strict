//! `@dataclass` synthesis, inherited field collection, and base/order flag refresh.

use std::collections::{BTreeSet, HashSet};

use crate::analysis::check_ctx::CheckContext;
use crate::analysis::decls::dataclass::aliases::{has_dc_flag, has_dc_flag_false, is_frozen_dc};
use crate::analysis::decls::dataclass::check::{check_dc_frozen_inheritance, check_dc_mutable_defaults};
use crate::syntax::ast::{ExprKind, Stmt, StmtKind};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType};

fn collect_dc_rec(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>, fields: &mut Vec<FieldSpec>, frozen: &mut bool)
{
    let res = match ty { TType::TypeRef(_) | TType::GenericRef(_) => resolve_type(ty, env), _ => ty.clone() };
    if let TType::Union(ms) = &res
    {
        if ms.is_empty() || !ms.iter().all(|m| matches!(resolve_type(m, env), TType::Class(_))) { return; }
        let mut branch_fs: Vec<Vec<FieldSpec>> = Vec::with_capacity(ms.len());
        for m in ms
        {
            let mut bf = Vec::new();
            let mut frz = false;
            collect_dc_rec(m, env, &mut seen.clone(), &mut bf, &mut frz);
            *frozen |= frz;
            branch_fs.push(bf);
        }
        if let Some((first, rest)) = branch_fs.split_first()
        {
            for f0 in first
            {
                if rest.iter().all(|bf| bf.iter().any(|x| x.name == f0.name))
                {
                    let all_f: Vec<&FieldSpec> = branch_fs.iter().filter_map(|bf| bf.iter().find(|x| x.name == f0.name)).collect();
                    let ty = if all_f.iter().all(|x| x.ty == f0.ty) { f0.ty.clone() } else { TType::Never };
                    let m = FieldSpec { name: f0.name.clone(), ty, required: all_f.iter().all(|x| x.required), is_private: all_f.iter().any(|x| x.is_private), has_default: all_f.iter().all(|x| x.has_default), dc_init: all_f.iter().all(|x| x.dc_init), dc_kw_only: if all_f.iter().all(|x| x.dc_kw_only == f0.dc_kw_only) { f0.dc_kw_only } else { None }, dc_compare: all_f.iter().any(|x| x.dc_compare), dc_init_only: all_f.iter().any(|x| x.dc_init_only), is_class_var: all_f.iter().any(|x| x.is_class_var) };
                    if let Some(pos) = fields.iter().position(|x| x.name == m.name) { fields[pos] = m; } else { fields.push(m); }
                }
            }
        }
        return;
    }
    let TType::Class(c) = res else { return; };
    if !seen.insert(c.def_id.clone()) { return; }
    if c.is_frozen { *frozen = true; }
    if !c.base_types.is_empty() { for bt in &c.base_types { collect_dc_rec(bt, env, seen, fields, frozen); } }
    else { for bn in &c.bases { collect_dc_rec(&TType::TypeRef(bn.clone()), env, seen, fields, frozen); } }
    for f in &c.attrs
    {
        if let Some(pos) = fields.iter().position(|x| x.name == f.name) { fields[pos] = f.clone(); }
        else { fields.push(f.clone()); }
    }
}

/// Collect inherited `@dataclass` constructor params (honoring `init=False`, `kw_only=True`) and `is_frozen`.
pub(crate) fn collect_dataclass_info(cls: &ClassType, env: &TypeEnv) -> (Vec<ParamType>, bool)
{
    let (mut seen, mut fields, mut frozen) = (BTreeSet::new(), Vec::new(), cls.is_frozen);
    collect_dc_rec(&TType::Class(cls.clone()), env, &mut seen, &mut fields, &mut frozen);
    let params = fields.into_iter().filter(|a| a.dc_init).map(|a|
    {
        let kind = if a.dc_kw_only == Some(true) { ParamKind::KwOnly } else { ParamKind::PosOrKw };
        ParamType::with_kind(a.name, a.ty, !a.required || a.has_default, kind)
    }).collect();
    (params, frozen)
}

/// Refresh dataclass metadata flags from `env` while preserving generic `type_args` (`#235`).
pub(crate) fn refresh_cls_for_order(cls: &ClassType, env: &TypeEnv) -> ClassType
{
    let Some(TType::Class(latest)) = env.get(&cls.def_id).or_else(|| env.get(&cls.name).filter(|t| matches!(t, TType::Class(c) if c.def_id == cls.def_id))) else { return cls.clone(); };
    if cls.type_args.is_empty() && latest.type_params.is_empty() { return latest.clone(); }
    let mut out = cls.clone();
    out.is_dataclass = latest.is_dataclass;
    out.is_frozen = latest.is_frozen;
    out.is_ordered = latest.is_ordered;
    out.unsafe_hash = latest.unsafe_hash;
    out.dc_eq = latest.dc_eq;
    out
}

fn refresh_one_base(bt: &mut TType, env: &TypeEnv)
{
    if let TType::Union(ms) = bt { for m in ms { refresh_one_base(m, env); } return; }
    let (did, name, args, is_gen_inst) = match bt { TType::Class(bc) => (bc.def_id.clone(), bc.name.clone(), bc.type_args.clone(), !bc.type_args.is_empty()), _ => return };
    if is_gen_inst || !args.is_empty() { return; }
    if let Some(TType::Class(latest)) = env.get(&did).or_else(|| env.get(&name).filter(|t| matches!(t, TType::Class(c) if c.def_id == did)))
    {
        if latest.type_params.is_empty() { *bt = TType::Class(latest.clone()); }
    }
}

/// Refresh `cls.base_types` from the latest `env` while keeping instantiated generic `type_args` (`#90`, `#112`).
pub(crate) fn refresh_class_bases(cls: &mut ClassType, env: &TypeEnv)
{
    for bt in &mut cls.base_types { refresh_one_base(bt, env); }
}

/// Validate `#86`/`#131`/`#167`: ordering (ignoring `kw_only`) and no mutable literal defaults.
pub(super) fn check_dataclass_fields(stmt: &Stmt, params: &[ParamType], ctx: &mut CheckContext)
{
    let mut seen_default = false;
    for p in params
    {
        if p.kind == ParamKind::KwOnly { continue; }
        if p.has_default { seen_default = true; }
        else if seen_default
        {
            ctx.span_error(stmt.span, "TY204", format!("Non-default dataclass field '{}' follows default field", p.name));
        }
    }
    check_dc_mutable_defaults(stmt, ctx);
}

/// Synthesize `__init__`, `match_args`, `is_dataclass`, `is_ordered`, and inherited `is_frozen` (`#82`, `#128`, `#131`, `#160`).
pub(crate) fn synthesize_dataclass(stmt: &Stmt, cls_t: &mut ClassType, has_dc: bool, has_init: bool, ctx: &mut CheckContext)
{
    let StmtKind::ClassDef { decorators, .. } = &stmt.kind else { return; };
    refresh_class_bases(cls_t, &ctx.type_env);
    let mut inh_dc = false;
    for bt in &cls_t.base_types
    {
        match resolve_type(bt, &ctx.type_env)
        {
            TType::Class(bc) => { if bc.is_dataclass { inh_dc = true; } if bc.is_ordered { cls_t.is_ordered = true; } }
            TType::Union(ms) if crate::types::_union_base::is_class_union(&TType::Union(ms.clone()), &ctx.type_env) =>
            {
                let cs: Vec<_> = ms.iter().filter_map(|m| match resolve_type(m, &ctx.type_env) { TType::Class(c) => Some(c), _ => None }).collect();
                if cs.iter().any(|c| c.is_dataclass) { inh_dc = true; }
                if !cs.is_empty() && cs.iter().all(|c| c.is_ordered) { cls_t.is_ordered = true; }
            }
            _ => {}
        }
    }
    if !has_dc
    {
        if inh_dc && !cls_t.is_frozen { cls_t.is_frozen = collect_dataclass_info(cls_t, &ctx.type_env).1; }
        return;
    }
    cls_t.is_dataclass = true;
    let own_frozen = is_frozen_dc(decorators, &ctx.dc_aliases);
    check_dc_frozen_inheritance(stmt, cls_t, own_frozen, ctx);
    if own_frozen { cls_t.is_frozen = true; }
    if has_dc_flag(decorators, &ctx.dc_aliases, "unsafe_hash") { cls_t.unsafe_hash = true; }
    let eq_false = decorators.iter().any(|d| crate::analysis::decls::dataclass::is_dc_dec(d, &ctx.dc_aliases) && matches!(&d.kind, ExprKind::Call { keywords, .. }
        if keywords.iter().any(|(k, v)| k.as_deref() == Some("eq") && matches!(&v.kind, ExprKind::Bool(false)))));
    if eq_false { cls_t.dc_eq = false; }
    if has_dc_flag(decorators, &ctx.dc_aliases, "order") { cls_t.is_ordered = true; }
    if has_dc_flag(decorators, &ctx.dc_aliases, "kw_only") { for a in &mut cls_t.attrs { if a.dc_kw_only.is_none() { a.dc_kw_only = Some(true); } } }
    let (params, inh_frozen) = collect_dataclass_info(cls_t, &ctx.type_env);
    if inh_frozen { cls_t.is_frozen = true; }
    if cls_t.match_args.is_none()
    {
        let init_only: HashSet<&str> = cls_t.attrs.iter().filter(|a| a.dc_init_only).map(|a| a.name.as_str()).collect();
        cls_t.match_args = Some(params.iter().filter(|p| !init_only.contains(p.name.as_str())).map(|p| p.name.clone()).collect());
    }
    let init_false = has_dc_flag_false(decorators, &ctx.dc_aliases, "init");
    if !has_init && !init_false
    {
        check_dataclass_fields(stmt, &params, ctx);
        let mut init_params = Vec::with_capacity(params.len() + 1);
        init_params.push(ParamType::new("self", TType::TypeRef(cls_t.def_id.clone()), false));
        init_params.extend(params);
        let init_fn = FuncType
        {
            params: init_params, ret: Box::new(TType::none()),
            type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(),
            overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new(),
        };
        cls_t.methods.retain(|(mn, _)| mn != "__init__");
        cls_t.methods.push(("__init__".to_string(), init_fn));
    }
    else { check_dataclass_fields(stmt, &[], ctx); }
}
