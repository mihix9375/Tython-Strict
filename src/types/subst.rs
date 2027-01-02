//! Generic type-variable collection, substitution, and argument application helpers.

use std::collections::HashMap;

use crate::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, ParamType, PropertySpec, TType,
    TypedDictShape,
};

/// Collect free `TypeVar` names from `ty` in encounter order.
pub fn collect_type_vars(ty: &TType, out: &mut Vec<String>)
{
    match ty
    {
        TType::TypeVar { name, bound } =>
        {
            if !out.contains(name) { out.push(name.clone()); }
            if let Some(b) = bound { collect_type_vars(b, out); }
        }
        TType::Class(c) =>
        {
            for a in &c.type_args { collect_type_vars(a, out); }
            for bt in &c.base_types { collect_type_vars(bt, out); }
            for f in &c.attrs { collect_type_vars(&f.ty, out); }
            for p in &c.properties { collect_type_vars(&p.ty, out); if let Some(st) = &p.setter_ty { collect_type_vars(st, out); } }
            for (_, f) in &c.methods { collect_func_type_vars(f, out); }
        }
        TType::Interface(i) =>
        {
            for f in &i.attrs { collect_type_vars(&f.ty, out); }
            for (_, f) in &i.methods { collect_func_type_vars(f, out); }
        }
        TType::List(e) | TType::Set(e) | TType::Sequence(e) | TType::Iterable(e)
        | TType::Iterator(e) | TType::AsyncIterable(e) | TType::AsyncIterator(e)
        | TType::DictView(e) | TType::Awaitable(e) | TType::TypeGuard(e) | TType::TypeIs(e) | TType::Type(e) => collect_type_vars(e, out),
        TType::Generator(g) => { collect_type_vars(&g.0, out); collect_type_vars(&g.1, out); collect_type_vars(&g.2, out); }
        TType::AsyncGenerator(g) => { collect_type_vars(&g.0, out); collect_type_vars(&g.1, out); }
        TType::Dict(k, v) => { collect_type_vars(k, out); collect_type_vars(v, out); }
        TType::Mapping(kv) => { collect_type_vars(&kv.0, out); collect_type_vars(&kv.1, out); }
        TType::GenericRef(b) => for a in &b.1 { collect_type_vars(a, out); },
        TType::Tuple { elems, .. } | TType::Union(elems) => for e in elems { collect_type_vars(e, out); },
        TType::TypedDict(s) => for f in &s.fields { collect_type_vars(&f.ty, out); },
        TType::Func(fn_t) => collect_func_type_vars(fn_t, out),
        _ => {}
    }
}

/// Apply positional generic `args` to `ty`, filling trailing `tp_defaults` when available.
pub fn apply_generic_args(ty: &TType, args: &[TType]) -> Option<TType>
{
    let (mut t_params, t_defs): (Vec<String>, Vec<Option<TType>>) = match ty
    {
        TType::Class(c) => (c.type_params.clone(), c.tp_defaults.clone()),
        TType::Interface(i) => (i.type_params.clone(), i.tp_defaults.clone()),
        _ => (Vec::new(), Vec::new()),
    };
    if t_params.is_empty() { collect_type_vars(ty, &mut t_params); }
    if args.len() > t_params.len() { return None; }
    let mut full = args.to_vec();
    for i in full.len()..t_params.len() { full.push(t_defs.get(i).and_then(|d| d.clone())?); }
    let mapping: HashMap<String, TType> = t_params.into_iter().zip(full).collect();
    Some(substitute_type_vars(ty, &mapping))
}

/// Recursively substitute `TType::TypeVar` occurrences using `mapping`.
pub fn substitute_type_vars(ty: &TType, mapping: &HashMap<String, TType>) -> TType
{
    if mapping.is_empty() { return ty.clone(); }
    let sub = |t: &TType| Box::new(substitute_type_vars(t, mapping));
    match ty
    {
        TType::TypeVar { name, .. } => mapping.get(name).cloned().unwrap_or_else(|| ty.clone()),
        TType::GenericRef(b) => TType::GenericRef(Box::new((
            b.0.clone(),
            b.1.iter().map(|a| substitute_type_vars(a, mapping)).collect(),
        ))),
        TType::List(e) => TType::List(sub(e)),
        TType::Set(e) => TType::Set(sub(e)),
        TType::Sequence(e) => TType::Sequence(sub(e)),
        TType::Iterable(e) => TType::Iterable(sub(e)),
        TType::Iterator(e) => TType::Iterator(sub(e)),
        TType::AsyncIterable(e) => TType::AsyncIterable(sub(e)),
        TType::AsyncIterator(e) => TType::AsyncIterator(sub(e)),
        TType::Generator(g) => TType::Generator(Box::new((substitute_type_vars(&g.0, mapping), substitute_type_vars(&g.1, mapping), substitute_type_vars(&g.2, mapping)))),
        TType::AsyncGenerator(g) => TType::AsyncGenerator(Box::new((substitute_type_vars(&g.0, mapping), substitute_type_vars(&g.1, mapping)))),
        TType::DictView(e) => TType::DictView(sub(e)),
        TType::Awaitable(e) => TType::Awaitable(sub(e)),
        TType::TypeGuard(e) => TType::TypeGuard(sub(e)),
        TType::TypeIs(e) => TType::TypeIs(sub(e)),
        TType::Type(e) => TType::Type(sub(e)),
        TType::Dict(k, v) => TType::Dict(sub(k), sub(v)),
        TType::Mapping(kv) => TType::Mapping(Box::new((
            substitute_type_vars(&kv.0, mapping),
            substitute_type_vars(&kv.1, mapping),
        ))),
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
        TType::Class(c) => TType::Class(subst_class(c, mapping)),
        TType::Interface(i) => TType::Interface(InterfaceType
        {
            name: i.name.clone(),
            attrs: subst_fields(&i.attrs, mapping),
            methods: i.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
            type_params: Vec::new(), tp_defaults: Vec::new(), tp_bounds: Vec::new(),
        }),
        _ => ty.clone(),
    }
}

fn subst_class(c: &ClassType, mapping: &HashMap<String, TType>) -> ClassType
{
    let type_args = if !c.type_args.is_empty()
    {
        c.type_args.iter().map(|a| substitute_type_vars(a, mapping)).collect()
    }
    else if !c.type_params.is_empty()
    {
        c.type_params
            .iter()
            .map(|tp| mapping.get(tp).cloned().unwrap_or_else(|| TType::TypeVar { name: tp.clone(), bound: None }))
            .collect()
    }
    else { Vec::new() };
    ClassType
    {
        def_id: c.def_id.clone(), name: c.name.clone(),
        attrs: subst_fields(&c.attrs, mapping),
        methods: c.methods.iter().map(|(n, f)| (n.clone(), subst_func(f, mapping))).collect(),
        bases: c.bases.clone(),
        base_types: c.base_types.iter().map(|bt| substitute_type_vars(bt, mapping)).collect(),
        type_params: Vec::new(), type_args,
        private_methods: c.private_methods.clone(),
        properties: c.properties.iter().map(|p| PropertySpec
        {
            name: p.name.clone(), ty: substitute_type_vars(&p.ty, mapping), has_setter: p.has_setter,
            setter_ty: p.setter_ty.as_ref().map(|s| substitute_type_vars(s, mapping)), is_private: p.is_private,
        }).collect(),
        static_methods: c.static_methods.clone(), class_methods: c.class_methods.clone(),
        is_frozen: c.is_frozen, is_dataclass: c.is_dataclass, is_ordered: c.is_ordered,
        match_args: c.match_args.clone(), unsafe_hash: c.unsafe_hash, dc_eq: c.dc_eq,
        abstract_methods: c.abstract_methods.clone(), abstract_stub_methods: c.abstract_stub_methods.clone(), tp_defaults: Vec::new(), tp_bounds: Vec::new(),
        enum_members: c.enum_members.clone(), is_enum_flag: c.is_enum_flag, is_newtype: c.is_newtype,
    }
}

fn subst_fields(fields: &[FieldSpec], mapping: &HashMap<String, TType>) -> Vec<FieldSpec>
{
    fields.iter().map(|f| FieldSpec
    {
        name: f.name.clone(), ty: substitute_type_vars(&f.ty, mapping),
        required: f.required, is_private: f.is_private, has_default: f.has_default,
        dc_init: f.dc_init, dc_kw_only: f.dc_kw_only, dc_compare: f.dc_compare, dc_init_only: f.dc_init_only,
        is_class_var: f.is_class_var,
    }).collect()
}

fn collect_func_type_vars(fn_t: &FuncType, out: &mut Vec<String>)
{
    let mut inner = Vec::new();
    for p in &fn_t.params { collect_type_vars(&p.ty, &mut inner); }
    collect_type_vars(&fn_t.ret, &mut inner);
    for tv in inner { if !fn_t.type_params.contains(&tv) && !out.contains(&tv) { out.push(tv); } }
}

fn subst_func(fn_t: &FuncType, mapping: &HashMap<String, TType>) -> FuncType
{
    let owned: HashMap<String, TType>;
    let eff = if fn_t.type_params.is_empty() { mapping }
    else
    {
        owned = mapping.iter().filter(|(k, _)| !fn_t.type_params.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        &owned
    };
    let params = fn_t.params.iter().map(|p| ParamType::with_kind(
        p.name.clone(), substitute_type_vars(&p.ty, eff), p.has_default, p.kind,
    )).collect();
    FuncType
    {
        params, ret: Box::new(substitute_type_vars(&fn_t.ret, eff)), type_params: fn_t.type_params.clone(),
        is_async: f_async(fn_t), any_params: fn_t.any_params, is_lru_wrapped: fn_t.is_lru_wrapped,
        orderable_tps: fn_t.orderable_tps.clone(),
        overloads: fn_t.overloads.iter().map(|o| subst_func(o, eff)).collect(),
        param_spec: fn_t.param_spec.clone(),
        tp_bounds: fn_t.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| substitute_type_vars(b, eff)).collect(), *c)).collect(),
    }
}
fn f_async(f: &FuncType) -> bool { f.is_async }
