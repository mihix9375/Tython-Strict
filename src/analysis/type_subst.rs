//! Generic type variable substitution, MRO linearization, and member collection.

use std::collections::{BTreeSet, HashMap};

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType,
    TypedDictShape,
};

/// Full member bundle collected across a class's MRO.
#[derive(Debug, Default)]
pub(crate) struct ClassBundle
{
    pub attrs: HashMap<String, FieldSpec>,
    pub methods: HashMap<String, FuncType>,
    pub properties: HashMap<String, PropertySpec>,
    pub static_methods: BTreeSet<String>,
    pub class_methods: BTreeSet<String>,
    pub private_methods: BTreeSet<String>,
}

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
        TType::Class(c) => TType::Class(ClassType
        {
            name: c.name.clone(), attrs: subst_fields(&c.attrs, mapping),
            methods: c.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
            bases: c.bases.clone(), base_types: c.base_types.iter().map(|bt| substitute_type_vars(bt, mapping)).collect(),
            type_params: Vec::new(), private_methods: c.private_methods.clone(),
            properties: c.properties.iter().map(|p| PropertySpec
            {
                name: p.name.clone(), ty: substitute_type_vars(&p.ty, mapping), has_setter: p.has_setter,
                setter_ty: p.setter_ty.as_ref().map(|s| substitute_type_vars(s, mapping)), is_private: p.is_private,
            }).collect(),
            static_methods: c.static_methods.clone(), class_methods: c.class_methods.clone(), is_frozen: c.is_frozen,
        }),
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
    FuncType { params, ret: Box::new(substitute_type_vars(&fn_t.ret, mapping)), type_params: fn_t.type_params.clone(), is_async: fn_t.is_async }
}

fn push_mro_post(ty: &TType, env: &TypeEnv, seen: &mut BTreeSet<String>, out: &mut Vec<TType>)
{
    let res = match ty { TType::TypeRef(_) => resolve_type(ty, env), _ => ty.clone() };
    match &res
    {
        TType::Class(c) =>
        {
            if !seen.insert(c.name.clone()) { return; }
            if !c.base_types.is_empty() { for bt in c.base_types.iter().rev() { push_mro_post(bt, env, seen, out); } }
            else { for bn in c.bases.iter().rev() { push_mro_post(&TType::TypeRef(bn.clone()), env, seen, out); } }
            out.push(res);
        }
        TType::Interface(i) => { if seen.insert(i.name.clone()) { out.push(res); } }
        _ => {}
    }
}

fn mro_order(ty: &TType, env: &TypeEnv, include_self: bool) -> Vec<TType>
{
    let (mut seen, mut order) = (BTreeSet::new(), Vec::new());
    push_mro_post(ty, env, &mut seen, &mut order);
    if !include_self && !order.is_empty() { order.pop(); }
    order
}

fn bundle_from_order(order: &[TType], include_ifaces: bool) -> ClassBundle
{
    let mut b = ClassBundle::default();
    for node in order
    {
        match node
        {
            TType::Class(c) =>
            {
                for a in &c.attrs { b.attrs.insert(a.name.clone(), a.clone()); }
                for p in &c.properties { b.properties.insert(p.name.clone(), p.clone()); }
                for (mn, mf) in &c.methods
                {
                    b.methods.insert(mn.clone(), mf.clone());
                    if c.static_methods.contains(mn) { b.static_methods.insert(mn.clone()); } else { b.static_methods.remove(mn); }
                    if c.class_methods.contains(mn) { b.class_methods.insert(mn.clone()); } else { b.class_methods.remove(mn); }
                    if c.private_methods.contains(mn) { b.private_methods.insert(mn.clone()); } else { b.private_methods.remove(mn); }
                }
            }
            TType::Interface(i) if include_ifaces =>
            {
                for a in &i.attrs { b.attrs.insert(a.name.clone(), a.clone()); }
                for (mn, mf) in &i.methods { b.methods.insert(mn.clone(), mf.clone()); }
            }
            _ => {}
        }
    }
    b
}

pub(crate) fn collect_class_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(ty, env, true), true) }
pub(crate) fn collect_concrete_bundle(ty: &TType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(ty, env, true), false) }
pub(crate) fn collect_base_bundle(cls: &ClassType, env: &TypeEnv) -> ClassBundle { bundle_from_order(&mro_order(&TType::Class(cls.clone()), env, false), true) }

/// Collect own and inherited attributes and methods of a `ClassType` or `InterfaceType`.
pub fn collect_class_members(ty: &TType, env: &TypeEnv) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let b = collect_class_bundle(ty, env);
    (b.attrs, b.methods)
}

fn check_private_in_order(order: &[TType], member: &str) -> Option<String>
{
    for node in order.iter().rev()
    {
        if let TType::Class(c) = node
        {
            if let Some(a) = c.attrs.iter().find(|a| a.name == member) { return if a.is_private { Some(c.name.clone()) } else { None }; }
            if let Some(p) = c.properties.iter().find(|p| p.name == member) { return if p.is_private { Some(c.name.clone()) } else { None }; }
            if c.methods.iter().any(|(mn, _)| mn == member) { return if c.private_methods.contains(member) { Some(c.name.clone()) } else { None }; }
        }
    }
    None
}

/// Return the owning class name if `member` is private on `ty` or an ancestor, else `None`.
pub fn find_private_owner(ty: &TType, member: &str, env: &TypeEnv) -> Option<String> { check_private_in_order(&mro_order(ty, env, true), member) }

pub(crate) fn find_private_owner_in_bases(cls: &ClassType, member: &str, env: &TypeEnv) -> Option<String> { check_private_in_order(&mro_order(&TType::Class(cls.clone()), env, false), member) }
