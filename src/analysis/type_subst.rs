//! Generic type variable substitution and re-exports of MRO bundle helpers.

use std::collections::HashMap;

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;
use crate::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType,
    TypedDictShape,
};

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
    let mut t_params: Vec<String> = match ty
    {
        TType::Class(c) => c.type_params.clone(),
        TType::Interface(i) => i.type_params.clone(),
        _ => Vec::new(),
    };
    if t_params.is_empty() { collect_type_vars(ty, &mut t_params); }
    if args.len() != t_params.len()
    {
        diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY102", format!("Type '{name}' expects {} type args, got {}", t_params.len(), args.len())));
        return ty.clone();
    }
    let mapping: HashMap<String, TType> = t_params.into_iter().zip(args.iter().cloned()).collect();
    substitute_type_vars(ty, &mapping)
}

fn collect_type_vars(ty: &TType, out: &mut Vec<String>)
{
    match ty
    {
        TType::TypeVar { name, .. } => if !out.contains(name) { out.push(name.clone()); },
        TType::List(e) | TType::Set(e) | TType::Iterable(e) | TType::Iterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::Type(e) => collect_type_vars(e, out),
        TType::Dict(k, v) => { collect_type_vars(k, out); collect_type_vars(v, out); }
        TType::Tuple { elems, .. } | TType::Union(elems) => for e in elems { collect_type_vars(e, out); },
        TType::TypedDict(s) => for f in &s.fields { collect_type_vars(&f.ty, out); },
        TType::Func(fn_t) => { for p in &fn_t.params { collect_type_vars(&p.ty, out); } collect_type_vars(&fn_t.ret, out); }
        _ => {}
    }
}

/// Recursively substitute `TType::TypeVar` occurrences using `mapping`.
pub fn substitute_type_vars(ty: &TType, mapping: &HashMap<String, TType>) -> TType
{
    if mapping.is_empty() { return ty.clone(); }
    let sub = |t: &TType| Box::new(substitute_type_vars(t, mapping));
    match ty
    {
        TType::TypeVar { name, .. } => mapping.get(name).cloned().unwrap_or_else(|| ty.clone()),
        TType::List(e) => TType::List(sub(e)),
        TType::Set(e) => TType::Set(sub(e)),
        TType::Iterable(e) => TType::Iterable(sub(e)),
        TType::Iterator(e) => TType::Iterator(sub(e)),
        TType::DictView(e) => TType::DictView(sub(e)),
        TType::Awaitable(e) => TType::Awaitable(sub(e)),
        TType::Type(e) => TType::Type(sub(e)),
        TType::Dict(k, v) => TType::Dict(sub(k), sub(v)),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| substitute_type_vars(e, mapping)).collect(), variadic: *variadic },
        TType::Union(ms) => make_union(ms.iter().map(|m| substitute_type_vars(m, mapping)).collect()),
        TType::TypedDict(s) => TType::TypedDict(TypedDictShape { name: s.name.clone(), fields: subst_fields(&s.fields, mapping) }),
        TType::Func(fn_t) => TType::Func(subst_func(fn_t, mapping)),
        TType::Class(c) =>
        {
            let type_args = if !c.type_args.is_empty()
            {
                c.type_args.iter().map(|a| substitute_type_vars(a, mapping)).collect()
            }
            else if !c.type_params.is_empty()
            {
                c.type_params.iter().map(|tp| mapping.get(tp).cloned().unwrap_or_else(|| TType::TypeVar { name: tp.clone(), bound: None })).collect()
            }
            else { Vec::new() };
            TType::Class(ClassType
            {
                name: c.name.clone(), attrs: subst_fields(&c.attrs, mapping),
                methods: c.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
                bases: c.bases.clone(), base_types: c.base_types.iter().map(|bt| substitute_type_vars(bt, mapping)).collect(),
                type_params: Vec::new(), type_args, private_methods: c.private_methods.clone(),
                properties: c.properties.iter().map(|p| PropertySpec
                {
                    name: p.name.clone(), ty: substitute_type_vars(&p.ty, mapping), has_setter: p.has_setter,
                    setter_ty: p.setter_ty.as_ref().map(|s| substitute_type_vars(s, mapping)), is_private: p.is_private,
                }).collect(),
                static_methods: c.static_methods.clone(), class_methods: c.class_methods.clone(), is_frozen: c.is_frozen,
                is_dataclass: c.is_dataclass, match_args: c.match_args.clone(),
            })
        }
        TType::Interface(i) => TType::Interface(InterfaceType
        {
            name: i.name.clone(), attrs: subst_fields(&i.attrs, mapping),
            methods: i.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(), type_params: Vec::new(),
        }),
        _ => ty.clone(),
    }
}

fn subst_fields(fields: &[FieldSpec], mapping: &HashMap<String, TType>) -> Vec<FieldSpec>
{
    fields.iter().map(|f| FieldSpec::with_default(f.name.clone(), substitute_type_vars(&f.ty, mapping), f.required, f.is_private, f.has_default)).collect()
}

fn subst_func(fn_t: &FuncType, mapping: &HashMap<String, TType>) -> FuncType
{
    let params = fn_t.params.iter().map(|p| ParamType::with_kind(p.name.clone(), substitute_type_vars(&p.ty, mapping), p.has_default, p.kind)).collect();
    FuncType { params, ret: Box::new(substitute_type_vars(&fn_t.ret, mapping)), type_params: fn_t.type_params.clone(), is_async: fn_t.is_async, any_params: fn_t.any_params }
}
