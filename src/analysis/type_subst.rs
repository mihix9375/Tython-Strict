//! Generic type variable substitution and C3 MRO class bundle adapters.

use std::collections::HashMap;

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;
use crate::types::mro::{c3_mro_nodes, collect_members_c3, find_private_owner_c3};
pub(crate) use crate::types::mro::MemberBundle as ClassBundle;
use crate::types::subst::{apply_generic_args, collect_type_vars};
pub use crate::types::subst::substitute_type_vars;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{ClassType, FieldSpec, FuncType, TType};

/// Return MRO nodes in **base-most to derived** order.
pub(crate) fn mro_order(ty: &TType, env: &TypeEnv, include_self: bool) -> Vec<TType>
{
    c3_mro_nodes(ty, env, include_self).into_iter().rev().collect()
}

pub(crate) fn collect_class_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(ty, env, true, true, true)
}

pub(crate) fn collect_concrete_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(ty, env, true, false, true)
}

pub(crate) fn collect_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(&TType::Class(cls.clone()), env, false, true, true)
}

pub(crate) fn collect_concrete_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle
{
    collect_members_c3(&TType::Class(cls.clone()), env, false, false, true)
}

/// Collect own and inherited attributes and methods of a `ClassType` or `InterfaceType`.
pub fn collect_class_members(ty: &TType, env: &TypeEnv) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let b = collect_class_bundle(ty, env);
    (b.attrs, b.methods)
}

/// Return `(owner_def_id, owner_name)` if `member` is private on `ty` or an ancestor, else `None`.
pub fn find_private_owner(ty: &TType, member: &str, env: &TypeEnv) -> Option<(String, String)>
{
    find_private_owner_c3(ty, member, env, true)
}

pub(crate) fn find_private_owner_in_bases(cls: &ClassType, member: &str, env: &TypeEnv) -> Option<(String, String)>
{
    find_private_owner_c3(&TType::Class(cls.clone()), member, env, false)
}

/// Substitute `args` into a generic `ClassType`, `InterfaceType`, or type alias.
pub fn instantiate_generic(
    ty: &TType, args: &[TType], diagnostics: &mut Vec<Diagnostic>, filename: &str, name: &str, span: Span,
) -> TType
{
    if let Some(inst) = apply_generic_args(ty, args)
    {
        match ty
        {
            TType::Class(c) => crate::analysis::expr::call_overload::check_explicit_tp_bounds(&c.type_params, &c.tp_bounds, args, &Default::default(), filename, span, diagnostics),
            TType::Interface(i) => crate::analysis::expr::call_overload::check_explicit_tp_bounds(&i.type_params, &i.tp_bounds, args, &Default::default(), filename, span, diagnostics),
            _ => {}
        }
        return inst;
    }
    let mut t_params: Vec<String> = match ty
    {
        TType::Class(c) => c.type_params.clone(),
        TType::Interface(i) => i.type_params.clone(),
        _ => Vec::new(),
    };
    if t_params.is_empty() { collect_type_vars(ty, &mut t_params); }
    diagnostics.push(Diagnostic::error_span(
        filename, span, "TY102",
        format!("Type '{name}' expects {} type args, got {}", t_params.len(), args.len()),
    ));
    ty.clone()
}
