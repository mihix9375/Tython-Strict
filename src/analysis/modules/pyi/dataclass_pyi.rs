//! `@dataclass` synthesis, `ClassVar` / `field(init=False)` extraction, and branch merging for `.pyi` stubs (`#294`).

use std::collections::{BTreeSet, HashMap};

use crate::analysis::decls::dataclass::aliases::{has_dc_flag, is_frozen_dc, DcAliases};
use crate::analysis::decls::dataclass::check::parse_dc_field;
use crate::analysis::decls::dataclass::synth::collect_dataclass_info;
use crate::analysis::decls::namedtuple::is_classvar_type_node;
use crate::analysis::modules::pyi::types::{resolve_pyi_type_node, type_node_base_name};
use crate::analysis::scope::{Symbol, SymbolKind};
use crate::syntax::ast::{Expr, InterfaceField, Stmt, StmtKind};
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{make_union, ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType};

/// Extract class fields from both `fields` and conditional `body` `VarDecl`s, honoring `ClassVar` and `field(...)`.
pub(super) fn extract_pyi_fields(
    fields: &[InterfaceField], body: &[Stmt], type_env: &TypeEnv,
    tp_set: &BTreeSet<String>, self_ref: &TType, is_typed_dict: bool, is_dc: bool,
) -> Vec<FieldSpec>
{
    let mut val_by_name: HashMap<&str, Option<&Expr>> = HashMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for stmt in body
    {
        if let StmtKind::VarDecl { name, value, .. } = &stmt.kind { val_by_name.insert(name.as_str(), value.as_ref()); }
    }
    let mut out = Vec::new();
    for f in fields
    {
        seen.insert(f.name.as_str());
        let val = val_by_name.get(f.name.as_str()).copied().flatten();
        out.push(build_field(&f.name, &f.type_ann, f.optional, val, type_env, tp_set, self_ref, is_typed_dict, is_dc));
    }
    for stmt in body
    {
        if let StmtKind::VarDecl { name, type_ann: Some(ann), value, .. } = &stmt.kind
        {
            if seen.insert(name.as_str())
            {
                out.push(build_field(name, ann, false, value.as_ref(), type_env, tp_set, self_ref, is_typed_dict, is_dc));
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_field(
    name: &str, ann: &crate::syntax::ast::TypeNode, optional: bool, value: Option<&Expr>,
    type_env: &TypeEnv, tp_set: &BTreeSet<String>, self_ref: &TType, is_typed_dict: bool, is_dc: bool,
) -> FieldSpec
{
    let base = type_node_base_name(ann);
    let is_cv = is_classvar_type_node(ann).is_some();
    let mut has_def = optional || value.is_some();
    let mut dc_init = !is_cv;
    let mut dc_kw_only = None;
    let mut dc_compare = true;
    if is_dc && !is_cv
    {
        if let Some(v) = value
        {
            let (hd, init, kw_o, cmp) = parse_dc_field(v, None);
            has_def = optional || hd;
            dc_init = init;
            dc_kw_only = kw_o;
            dc_compare = cmp;
        }
    }
    let req = if is_typed_dict { !optional && base != "NotRequired" } else { !optional };
    let ft = resolve_pyi_type_node(ann, type_env, tp_set, Some(self_ref));
    FieldSpec
    {
        name: name.to_string(), ty: ft, required: req, is_private: false,
        has_default: has_def || is_cv, dc_init, dc_kw_only, dc_compare, dc_init_only: false, is_class_var: is_cv,
    }
}

/// Apply `@dataclass` options (`frozen`, `kw_only`, `field(init=False)`, inherited fields) to a `.pyi` class.
pub(super) fn synthesize_pyi_dataclass(cls: &mut ClassType, decorators: &[Expr], type_env: &TypeEnv, self_ref: &TType)
{
    let mut aliases = DcAliases::default();
    aliases.direct.insert("dataclass".into());
    aliases.modules.insert("dataclasses".into());
    aliases.field_names.insert("field".into());
    let own_frozen = is_frozen_dc(decorators, &aliases);
    let cls_kw_only = has_dc_flag(decorators, &aliases, "kw_only");
    if cls_kw_only { for a in &mut cls.attrs { if !a.is_class_var && a.dc_kw_only.is_none() { a.dc_kw_only = Some(true); } } }
    cls.is_frozen = own_frozen;
    let (params, inh_frozen) = collect_dataclass_info(cls, type_env);
    cls.is_frozen = own_frozen || inh_frozen;
    cls.match_args = Some(params.iter().filter(|p| p.kind != ParamKind::KwOnly).map(|p| p.name.clone()).collect());
    if !cls.methods.iter().any(|(mn, _)| mn == "__init__")
    {
        let mut init_ps = vec![ParamType::new("self", self_ref.clone(), false)];
        init_ps.extend(params);
        cls.methods.push(("__init__".into(), FuncType::simple(init_ps, TType::none())));
    }
}

/// Merge two `.pyi` branches from an unknown `if`/`else` condition, unioning conflicting symbol types.
pub(super) fn merge_pyi_branches(
    base_syms: &mut HashMap<String, Symbol>, base_env: &mut TypeEnv,
    syms_a: HashMap<String, Symbol>, env_a: TypeEnv,
    syms_b: HashMap<String, Symbol>, env_b: TypeEnv,
)
{
    for (k, sa) in syms_a
    {
        if let Some(sb) = syms_b.get(&k)
        {
            let merged = if sa.ty == sb.ty { sa.ty } else { make_union(vec![sa.ty, sb.ty.clone()]) };
            let kind = if sa.kind == sb.kind { sa.kind } else { SymbolKind::Let };
            base_syms.insert(k.clone(), Symbol::new(&k, merged, kind, sa.line, sa.col, false));
        }
        else { base_syms.insert(k, sa); }
    }
    for (k, sb) in syms_b { base_syms.entry(k).or_insert(sb); }
    for (k, ta) in env_a
    {
        if let Some(tb) = env_b.get(&k)
        {
            let merged = if ta == *tb { ta } else { make_union(vec![ta, tb.clone()]) };
            base_env.insert(k, merged);
        }
        else { base_env.insert(k, ta); }
    }
    for (k, tb) in env_b { base_env.entry(k).or_insert(tb); }
}
