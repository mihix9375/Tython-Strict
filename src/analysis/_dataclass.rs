//! `@dataclass` alias resolution, field-order validation, constructor synthesis, and base refresh.

use std::collections::HashSet;

use crate::analysis::_dc_extra::{check_dc_frozen_inheritance, check_dc_mutable_defaults};
use crate::analysis::_init_check::collect_dataclass_info;
use crate::analysis::check_ctx::CheckContext;
use crate::syntax::ast::{Expr, ExprKind, ModuleNode, Stmt, StmtKind};
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{ClassType, FuncType, ParamType, TType};

/// Tracks how `dataclasses` symbols were imported in a module (`#87`).
#[derive(Debug, Default, Clone)]
pub struct DcAliases
{
    pub saw_dc_import: bool,
    pub direct: HashSet<String>,
    pub modules: HashSet<String>,
    pub field_names: HashSet<String>,
    pub replace_names: HashSet<String>,
}

impl DcAliases
{
    /// Scan top-level imports in `module` to discover `dataclass` / `field` / `dataclasses` bindings.
    pub fn from_module(module: &ModuleNode) -> Self
    {
        let mut out = Self::default();
        for stmt in &module.body
        {
            match &stmt.kind
            {
                StmtKind::Import { names } => for (n, a) in names
                {
                    if n == "dataclasses"
                    {
                        out.saw_dc_import = true;
                        out.modules.insert(a.clone().unwrap_or_else(|| "dataclasses".to_string()));
                    }
                },
                StmtKind::ImportFrom { module: m, names, level: 0 } if m == "dataclasses" =>
                {
                    out.saw_dc_import = true;
                    for (n, a) in names
                    {
                        let bound = a.clone().unwrap_or_else(|| n.clone());
                        if n == "dataclass" { out.direct.insert(bound); }
                        else if n == "field" { out.field_names.insert(bound); }
                        else if n == "replace" { out.replace_names.insert(bound); }
                        else if n == "*" { out.direct.insert("dataclass".to_string()); out.field_names.insert("field".to_string()); out.replace_names.insert("replace".to_string()); }
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn is_dc_name(&self, name: &str) -> bool
    {
        if self.direct.contains(name) { return true; }
        !self.saw_dc_import && name == "dataclass"
    }

    pub fn is_dc_mod(&self, name: &str) -> bool { self.modules.contains(name) }

    pub fn is_dc_field(&self, name: &str) -> bool { self.field_names.contains(name) }
    pub fn is_dc_replace(&self, name: &str) -> bool { self.replace_names.contains(name) }
}

fn dec_target(dec: &Expr) -> &Expr
{
    match &dec.kind { ExprKind::Call { func, .. } => func.as_ref(), _ => dec }
}

/// Return `true` if `dec` applies `@dataclass` (respecting aliases and bare-import rejection `#87`).
pub(crate) fn is_dc_dec(dec: &Expr, aliases: &DcAliases) -> bool
{
    match &dec_target(dec).kind
    {
        ExprKind::Name(id) => aliases.is_dc_name(id),
        ExprKind::Attribute { value, attr } if attr == "dataclass" =>
            matches!(&value.kind, ExprKind::Name(m) if aliases.is_dc_mod(m)),
        _ => false,
    }
}

fn has_dc_flag(decs: &[Expr], aliases: &DcAliases, flag: &str) -> bool
{
    decs.iter().any(|d|
    {
        is_dc_dec(d, aliases) && matches!(&d.kind, ExprKind::Call { keywords, .. }
            if keywords.iter().any(|(k, v)| k.as_deref() == Some(flag) && matches!(&v.kind, ExprKind::Bool(true))))
    })
}

/// Refresh `cls.base_types` from the latest `env` while keeping instantiated generic `type_args` (`#90`, `#112`).
pub(crate) fn refresh_class_bases(cls: &mut ClassType, env: &TypeEnv)
{
    for bt in &mut cls.base_types
    {
        let (name, args, is_gen_inst) = match bt { TType::Class(bc) => (bc.name.clone(), bc.type_args.clone(), !bc.type_args.is_empty()), _ => continue };
        if is_gen_inst || !args.is_empty() { continue; }
        if let Some(TType::Class(latest)) = env.get(&name) { if latest.type_params.is_empty() { *bt = TType::Class(latest.clone()); } }
    }
}

/// Return `true` if any decorator in `decs` is `@dataclass(..., <flag>=False)`.
pub(crate) fn has_dc_flag_false(decs: &[Expr], aliases: &DcAliases, flag: &str) -> bool
{
    decs.iter().any(|d|
    {
        is_dc_dec(d, aliases) && matches!(&d.kind, ExprKind::Call { keywords, .. }
            if keywords.iter().any(|(k, v)| k.as_deref() == Some(flag) && matches!(&v.kind, ExprKind::Bool(false))))
    })
}

/// Return `true` if any decorator in `decs` is `@dataclass(..., frozen=True)`.
pub(crate) fn is_frozen_dc(decs: &[Expr], aliases: &DcAliases) -> bool { has_dc_flag(decs, aliases, "frozen") }

/// Validate `#86`/`#131`/`#167`: ordering (ignoring `kw_only`) and no mutable literal defaults.
pub(crate) fn check_dataclass_fields(stmt: &Stmt, params: &[ParamType], ctx: &mut CheckContext)
{
    let mut seen_default = false;
    for p in params
    {
        if p.kind == crate::types::typesys::ParamKind::KwOnly { continue; }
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
        if let TType::Class(bc) = resolve_type(bt, &ctx.type_env)
        {
            if bc.is_dataclass { inh_dc = true; }
            if bc.is_ordered { cls_t.is_ordered = true; }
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
    let eq_false = decorators.iter().any(|d| is_dc_dec(d, &ctx.dc_aliases) && matches!(&d.kind, ExprKind::Call { keywords, .. }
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
        init_params.push(ParamType::new("self", TType::TypeRef(cls_t.name.clone()), false));
        init_params.extend(params);
        let init_fn = FuncType
        {
            params: init_params, ret: Box::new(TType::none()),
            type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(),
        };
        cls_t.methods.retain(|(mn, _)| mn != "__init__");
        cls_t.methods.push(("__init__".to_string(), init_fn));
    }
    else { check_dataclass_fields(stmt, &[], ctx); }
}
