//! Shared parameter-kind mapping and decorator query helpers for `.typy` and `.pyi`.

use crate::analysis::modules::pyi::types::expr_chain;
use crate::syntax::ast::{Expr, ExprKind, ParamKind as AstPK};
use crate::types::typesys::ParamKind;

/// Map AST `ParamKind` to semantic `ParamKind`.
pub(crate) fn map_param_kind(k: AstPK) -> ParamKind
{
    match k
    {
        AstPK::PosOnly => ParamKind::PosOnly,
        AstPK::PosOrKw => ParamKind::PosOrKw,
        AstPK::VarArgs => ParamKind::VarArgs,
        AstPK::KwOnly => ParamKind::KwOnly,
        AstPK::KwArgs => ParamKind::KwArgs,
    }
}

/// Return `true` if `decs` contains a decorator matching `name` (bare, dotted, or called).
pub(crate) fn has_dec_name(decs: &[Expr], name: &str) -> bool
{
    decs.iter().any(|d| match &d.kind
    {
        ExprKind::Name(id) => id == name,
        ExprKind::Attribute { attr, .. } => attr == name,
        ExprKind::Call { func, .. } => expr_chain(func).is_some_and(|c| c == name || c.ends_with(&format!(".{name}"))),
        _ => false,
    })
}

/// Return the property name if `decs` contains `@<prop>.<kind>` (e.g. `setter`/`deleter`).
pub(crate) fn prop_dec_target(decs: &[Expr], kind: &str) -> Option<String>
{
    decs.iter().find_map(|d| match &d.kind
    {
        ExprKind::Attribute { value, attr } if attr == kind =>
            if let ExprKind::Name(p) = &value.kind { Some(p.clone()) } else { None },
        _ => None,
    })
}
