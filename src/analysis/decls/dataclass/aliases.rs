//! `@dataclass` import alias resolution and decorator flag queries (`#87`).

use std::collections::{HashMap, HashSet};

use crate::syntax::ast::{Expr, ExprKind, ModuleNode, StmtKind};

/// Tracks how `dataclasses` symbols were imported in a module (`#87`).
#[derive(Debug, Default, Clone)]
pub struct DcAliases
{
    pub saw_dc_import: bool,
    pub direct: HashSet<String>,
    pub modules: HashSet<String>,
    pub field_names: HashSet<String>,
    pub replace_names: HashSet<String>,
    pub cm_direct: HashMap<String, bool>,
    pub cm_mods: HashSet<String>,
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
                    else if n == "contextlib" { out.cm_mods.insert(a.clone().unwrap_or_else(|| "contextlib".to_string())); }
                },
                StmtKind::ImportFrom { module: m, names, level: 0 } if m == "contextlib" =>
                {
                    for (n, a) in names
                    {
                        let bound = a.clone().unwrap_or_else(|| n.clone());
                        if n == "contextmanager" { out.cm_direct.insert(bound, false); }
                        else if n == "asynccontextmanager" { out.cm_direct.insert(bound, true); }
                        else if n == "*" { out.cm_direct.insert("contextmanager".into(), false); out.cm_direct.insert("asynccontextmanager".into(), true); }
                    }
                }
                StmtKind::ImportFrom { module: m, names, level: 0 } if m == "dataclasses" =>
                {
                    out.saw_dc_import = true;
                    for (n, a) in names
                    {
                        let bound = a.clone().unwrap_or_else(|| n.clone());
                        if n == "dataclass" { out.direct.insert(bound); }
                        else if n == "field" { out.field_names.insert(bound); }
                        else if n == "replace" { out.replace_names.insert(bound); }
                        else if n == "*"
                        {
                            out.direct.insert("dataclass".to_string());
                            out.field_names.insert("field".to_string());
                            out.replace_names.insert("replace".to_string());
                        }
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
    pub fn is_dc_field(&self, name: &str) -> bool
    {
        if self.field_names.contains(name) { return true; }
        !self.saw_dc_import && name == "field"
    }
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

pub(crate) fn has_dc_flag(decs: &[Expr], aliases: &DcAliases, flag: &str) -> bool
{
    decs.iter().any(|d|
    {
        is_dc_dec(d, aliases) && matches!(&d.kind, ExprKind::Call { keywords, .. }
            if keywords.iter().any(|(k, v)| k.as_deref() == Some(flag) && matches!(&v.kind, ExprKind::Bool(true))))
    })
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

/// Return `true` if any decorator in `decs` is `@dataclass(..., frozen=True)` using `DcAliases`.
pub(crate) fn is_frozen_dc(decs: &[Expr], aliases: &DcAliases) -> bool
{
    has_dc_flag(decs, aliases, "frozen")
}
