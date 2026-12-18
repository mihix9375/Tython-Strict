//! Generic type variable substitution and class/interface member collection.

use std::collections::{BTreeSet, HashMap};

use crate::diagnostics::Diagnostic;
use crate::syntax::token::Span;
use crate::types::subtyping::{resolve_type, TypeEnv};
use crate::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, ParamType, TType, TypedDictShape,
};

/// Substitute `args` into a generic `ClassType`, `InterfaceType`, or type alias.
pub fn instantiate_generic(
    ty: &TType,
    args: &[TType],
    diagnostics: &mut Vec<Diagnostic>,
    filename: &str,
    name: &str,
    span: Span,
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
        let msg = format!("Type '{name}' expects {} type args, got {}", t_params.len(), args.len());
        diagnostics.push(Diagnostic::error(filename, span.line, span.col, "TY102", msg));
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
        TType::List(e) | TType::Set(e) => collect_type_vars(e, out),
        TType::Dict(k, v) => { collect_type_vars(k, out); collect_type_vars(v, out); }
        TType::Tuple { elems, .. } | TType::Union(elems) => for e in elems { collect_type_vars(e, out); },
        TType::TypedDict(s) => for f in &s.fields { collect_type_vars(&f.ty, out); },
        TType::Func(fn_t) =>
        {
            for p in &fn_t.params { collect_type_vars(&p.ty, out); }
            collect_type_vars(&fn_t.ret, out);
        }
        _ => {}
    }
}

/// Recursively substitute `TType::TypeVar` occurrences using `mapping`.
pub fn substitute_type_vars(ty: &TType, mapping: &HashMap<String, TType>) -> TType
{
    if mapping.is_empty() { return ty.clone(); }
    match ty
    {
        TType::TypeVar { name, .. } => mapping.get(name).cloned().unwrap_or_else(|| ty.clone()),
        TType::List(e) => TType::List(Box::new(substitute_type_vars(e, mapping))),
        TType::Set(e) => TType::Set(Box::new(substitute_type_vars(e, mapping))),
        TType::Dict(k, v) => TType::Dict(
            Box::new(substitute_type_vars(k, mapping)),
            Box::new(substitute_type_vars(v, mapping)),
        ),
        TType::Tuple { elems, variadic } => TType::Tuple
        {
            elems: elems.iter().map(|e| substitute_type_vars(e, mapping)).collect(),
            variadic: *variadic,
        },
        TType::Union(ms) => make_union(ms.iter().map(|m| substitute_type_vars(m, mapping)).collect()),
        TType::TypedDict(s) => TType::TypedDict(TypedDictShape
        {
            name: s.name.clone(),
            fields: subst_fields(&s.fields, mapping),
        }),
        TType::Func(fn_t) => TType::Func(subst_func(fn_t, mapping)),
        TType::Class(c) => TType::Class(ClassType
        {
            name: c.name.clone(),
            attrs: subst_fields(&c.attrs, mapping),
            methods: c.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
            bases: c.bases.clone(),
            type_params: Vec::new(),
            private_methods: c.private_methods.clone(),
        }),
        TType::Interface(i) => TType::Interface(InterfaceType
        {
            name: i.name.clone(),
            attrs: subst_fields(&i.attrs, mapping),
            methods: i.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
            type_params: Vec::new(),
        }),
        _ => ty.clone(),
    }
}

fn subst_fields(fields: &[FieldSpec], mapping: &HashMap<String, TType>) -> Vec<FieldSpec>
{
    fields.iter().map(|f| FieldSpec::new(f.name.clone(), substitute_type_vars(&f.ty, mapping), f.required, f.is_private)).collect()
}

fn subst_func(fn_t: &FuncType, mapping: &HashMap<String, TType>) -> FuncType
{
    let params = fn_t.params.iter().map(|p| ParamType
    {
        name: p.name.clone(),
        ty: substitute_type_vars(&p.ty, mapping),
        has_default: p.has_default,
    }).collect();
    FuncType { params, ret: Box::new(substitute_type_vars(&fn_t.ret, mapping)), type_params: fn_t.type_params.clone() }
}

/// Collect own and inherited attributes and methods of a `ClassType` or `InterfaceType`.
pub fn collect_class_members(
    ty: &TType,
    env: &TypeEnv,
) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let mut seen = BTreeSet::new();
    collect_members_rec(ty, env, &mut seen)
}

fn collect_members_rec(
    ty: &TType,
    env: &TypeEnv,
    seen: &mut BTreeSet<String>,
) -> (HashMap<String, FieldSpec>, HashMap<String, FuncType>)
{
    let mut attrs = HashMap::new();
    let mut methods = HashMap::new();
    match ty
    {
        TType::Class(c) =>
        {
            if seen.insert(c.name.clone())
            {
                for base_name in &c.bases
                {
                    let base = resolve_type(&TType::TypeRef(base_name.clone()), env);
                    if matches!(base, TType::Class(_) | TType::Interface(_))
                    {
                        let (ba, bm) = collect_members_rec(&base, env, seen);
                        attrs.extend(ba);
                        methods.extend(bm);
                    }
                }
            }
            for a in &c.attrs { attrs.insert(a.name.clone(), a.clone()); }
            for (mn, mf) in &c.methods { methods.insert(mn.clone(), mf.clone()); }
        }
        TType::Interface(i) =>
        {
            for a in &i.attrs { attrs.insert(a.name.clone(), a.clone()); }
            for (mn, mf) in &i.methods { methods.insert(mn.clone(), mf.clone()); }
        }
        _ => {}
    }
    (attrs, methods)
}

/// Return the owning class name if `member` is private on `ty` or an ancestor, else `None`.
pub fn find_private_owner(ty: &TType, member: &str, env: &TypeEnv) -> Option<String>
{
    let mut seen = BTreeSet::new();
    find_private_rec(ty, member, env, &mut seen)
}

fn find_private_rec(ty: &TType, member: &str, env: &TypeEnv, seen: &mut BTreeSet<String>) -> Option<String>
{
    let TType::Class(c) = resolve_type(ty, env) else { return None; };
    if !seen.insert(c.name.clone()) { return None; }
    for a in &c.attrs { if a.name == member { return if a.is_private { Some(c.name) } else { None }; } }
    for (mn, _) in &c.methods
    {
        if mn == member { return if c.private_methods.contains(mn) { Some(c.name) } else { None }; }
    }
    for base_name in &c.bases
    {
        let base = resolve_type(&TType::TypeRef(base_name.clone()), env);
        if let Some(owner) = find_private_rec(&base, member, env, seen) { return Some(owner); }
    }
    None
}
