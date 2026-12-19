//! Generic type variable substitution and re-exports of MRO bundle helpers.

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;
use crate::types::subst::{apply_generic_args, collect_type_vars};
use crate::types::typesys::TType;

pub use crate::types::subst::substitute_type_vars;
pub(crate) use crate::analysis::_mro_bundle::{
    collect_base_bundle, collect_class_bundle, collect_concrete_base_bundle,
    collect_concrete_bundle, find_private_owner_in_bases, mro_order, ClassBundle,
};
pub use crate::analysis::_mro_bundle::{collect_class_members, find_private_owner};

/// Substitute `args` into a generic `ClassType`, `InterfaceType`, or type alias.
pub fn instantiate_generic(
    ty: &TType, args: &[TType], diagnostics: &mut Vec<Diagnostic>, filename: &str, name: &str, span: Span,
) -> TType
{
    if let Some(inst) = apply_generic_args(ty, args) { return inst; }
    let mut t_params: Vec<String> = match ty
    {
        TType::Class(c) => c.type_params.clone(),
        TType::Interface(i) => i.type_params.clone(),
        _ => Vec::new(),
    };
    if t_params.is_empty() { collect_type_vars(ty, &mut t_params); }
    diagnostics.push(Diagnostic::error(
        filename, span.line, span.col, "TY102",
        format!("Type '{name}' expects {} type args, got {}", t_params.len(), args.len()),
    ));
    ty.clone()
}
