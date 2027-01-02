//! Recursive self-type unfolding and graph-preserving cross-module type qualification.

use std::collections::HashMap;

use crate::types::subst::apply_generic_args;
use crate::types::subtyping::TypeEnv;
use crate::types::typesys::{
    is_internal_type_key, make_union, ClassType, FieldSpec, FuncType, InterfaceType, ModuleType,
    ParamType, PropertySpec, TType, TypedDictShape,
};

/// Recursively replace `TypeRef`/`GenericRef` matching `cls_name` or `self_ty.def_id` with `self_ty`.
pub fn unfold_self_type(ty: &TType, self_ty: &TType, cls_name: &str) -> TType
{
    let self_id = match self_ty { TType::Class(c) => Some(c.def_id.as_str()), _ => None };
    let is_self = |r: &str| r == "__Self__" || r == cls_name || self_id == Some(r);
    map_type_rec(ty, &|t| match t
    {
        TType::TypeRef(r) if is_self(r) => Some(self_ty.clone()),
        TType::GenericRef(b) if is_self(&b.0) =>
        {
            let args: Vec<TType> = b.1.iter().map(|a| unfold_self_type(a, self_ty, cls_name)).collect();
            if let TType::Class(c) = self_ty
            {
                if !c.type_params.is_empty() && c.type_params.len() == args.len()
                {
                    return Some(apply_generic_args(self_ty, &args).unwrap_or_else(|| self_ty.clone()));
                }
                if c.type_params.is_empty() && c.type_args == args { return Some(self_ty.clone()); }
                return Some(TType::GenericRef(Box::new((c.def_id.clone(), args))));
            }
            Some(TType::GenericRef(Box::new((b.0.clone(), args))))
        }
        _ => None,
    }, false)
}

/// Qualify intra-module `TypeRef`/`GenericRef` keys to canonical `def_id` / `{mod_uid}::{name}` keys
/// without inlining cyclic graphs, inserting every qualified entry into `env`.
pub fn qualify_exports(sym_tys: &mut [&mut TType], env: &mut TypeEnv, mod_uid: &str)
{
    let mut remap: HashMap<String, String> = HashMap::new();
    for (k, ty) in env.iter()
    {
        if is_internal_type_key(k) || matches!(ty, TType::Module(_)) || k.starts_with("__dc_") { continue; }
        let qk = match ty
        {
            TType::Class(c) => c.def_id.clone(),
            TType::TypeRef(r) if is_internal_type_key(r) => r.clone(),
            _ => format!("{mod_uid}::{k}"),
        };
        remap.insert(k.clone(), qk);
    }
    if remap.is_empty() { return; }
    let orig: Vec<(String, TType)> = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (k, v) in orig
    {
        let rw = rewrite_type_refs(&v, &remap);
        if let Some(qk) = remap.get(&k) { env.insert(qk.clone(), rw.clone()); }
        env.insert(k, rw);
    }
    for st in sym_tys { **st = rewrite_type_refs(st, &remap); }
}

/// Rewrite `TypeRef` and `GenericRef` names using `remap` across the full type graph.
pub fn rewrite_type_refs(ty: &TType, remap: &HashMap<String, String>) -> TType
{
    if remap.is_empty() { return ty.clone(); }
    map_type_rec(ty, &|t| match t
    {
        TType::TypeRef(r) if r != "object" =>
            remap.get(r).map(|q| TType::TypeRef(q.clone())),
        TType::GenericRef(b) =>
        {
            let head = remap.get(&b.0).cloned().unwrap_or_else(|| b.0.clone());
            let args: Vec<TType> = b.1.iter().map(|a| rewrite_type_refs(a, remap)).collect();
            Some(TType::GenericRef(Box::new((head, args))))
        }
        _ => None,
    }, true)
}

/// Copy all internal canonical type keys (`#` / `::`) from `src` into `dst`.
pub fn copy_internal_types(src: &TypeEnv, dst: &mut TypeEnv)
{
    for (k, v) in src
    {
        if is_internal_type_key(k) { dst.entry(k.clone()).or_insert_with(|| v.clone()); }
    }
}

/// Recursively copy all internal canonical type keys from `m` and any nested submodules into `dst`.
pub fn copy_module_internal_types(m: &ModuleType, dst: &mut TypeEnv)
{
    for (k, v) in &m.types
    {
        if is_internal_type_key(k) { dst.entry(k.clone()).or_insert_with(|| v.clone()); }
        if let TType::Module(sub) = v { copy_module_internal_types(sub, dst); }
    }
    for (_, v) in &m.members
    {
        if let TType::Module(sub) = v { copy_module_internal_types(sub, dst); }
    }
}

fn map_type_rec(ty: &TType, hook: &impl Fn(&TType) -> Option<TType>, enter_nominal: bool) -> TType
{
    if let Some(out) = hook(ty) { return out; }
    let go = |t: &TType| Box::new(map_type_rec(t, hook, enter_nominal));
    match ty
    {
        TType::GenericRef(b) => TType::GenericRef(Box::new((b.0.clone(), b.1.iter().map(|a| map_type_rec(a, hook, enter_nominal)).collect()))),
        TType::List(e) => TType::List(go(e)),
        TType::Set(e) => TType::Set(go(e)),
        TType::Sequence(e) => TType::Sequence(go(e)),
        TType::Iterable(e) => TType::Iterable(go(e)),
        TType::Iterator(e) => TType::Iterator(go(e)),
        TType::AsyncIterable(e) => TType::AsyncIterable(go(e)),
        TType::AsyncIterator(e) => TType::AsyncIterator(go(e)),
        TType::Generator(g) => TType::Generator(Box::new((map_type_rec(&g.0, hook, enter_nominal), map_type_rec(&g.1, hook, enter_nominal), map_type_rec(&g.2, hook, enter_nominal)))),
        TType::AsyncGenerator(g) => TType::AsyncGenerator(Box::new((map_type_rec(&g.0, hook, enter_nominal), map_type_rec(&g.1, hook, enter_nominal)))),
        TType::DictView(e) => TType::DictView(go(e)), TType::Awaitable(e) => TType::Awaitable(go(e)),
        TType::TypeGuard(e) => TType::TypeGuard(go(e)), TType::TypeIs(e) => TType::TypeIs(go(e)),
        TType::Type(e) => TType::Type(go(e)), TType::Dict(k, v) => TType::Dict(go(k), go(v)),
        TType::Mapping(kv) => TType::Mapping(Box::new((map_type_rec(&kv.0, hook, enter_nominal), map_type_rec(&kv.1, hook, enter_nominal)))),
        TType::Tuple { elems, variadic } => TType::Tuple { elems: elems.iter().map(|e| map_type_rec(e, hook, enter_nominal)).collect(), variadic: *variadic },
        TType::Union(ms) => make_union(ms.iter().map(|m| map_type_rec(m, hook, enter_nominal)).collect()),
        TType::TypedDict(s) => TType::TypedDict(TypedDictShape
        {
            name: s.name.clone(),
            fields: s.fields.iter().map(|f| map_field(f, |t| map_type_rec(t, hook, enter_nominal))).collect(),
        }),
        TType::Func(f) => TType::Func(map_func(f, |t| map_type_rec(t, hook, enter_nominal))),
        TType::Interface(i) if enter_nominal => TType::Interface(InterfaceType
        {
            name: i.name.clone(),
            attrs: i.attrs.iter().map(|f| map_field(f, |t| map_type_rec(t, hook, enter_nominal))).collect(),
            methods: i.methods.iter().map(|(n, f)| (n.clone(), map_func(f, |t| map_type_rec(t, hook, enter_nominal)))).collect(),
            type_params: i.type_params.clone(),
            tp_defaults: i.tp_defaults.iter().map(|d| d.as_ref().map(|t| map_type_rec(t, hook, enter_nominal))).collect(),
            tp_bounds: i.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| map_type_rec(b, hook, enter_nominal)).collect(), *c)).collect(),
        }),
        TType::Class(c) if enter_nominal => TType::Class(ClassType
        {
            def_id: c.def_id.clone(), name: c.name.clone(),
            attrs: c.attrs.iter().map(|f| map_field(f, |t| map_type_rec(t, hook, enter_nominal))).collect(),
            methods: c.methods.iter().map(|(n, f)| (n.clone(), map_func(f, |t| map_type_rec(t, hook, enter_nominal)))).collect(),
            bases: c.bases.clone(),
            base_types: c.base_types.iter().map(|bt| map_type_rec(bt, hook, enter_nominal)).collect(),
            type_params: c.type_params.clone(),
            type_args: c.type_args.iter().map(|a| map_type_rec(a, hook, enter_nominal)).collect(),
            private_methods: c.private_methods.clone(),
            properties: c.properties.iter().map(|p| PropertySpec
            {
                name: p.name.clone(), ty: map_type_rec(&p.ty, hook, enter_nominal), has_setter: p.has_setter,
                setter_ty: p.setter_ty.as_ref().map(|st| map_type_rec(st, hook, enter_nominal)), is_private: p.is_private,
            }).collect(),
            static_methods: c.static_methods.clone(), class_methods: c.class_methods.clone(),
            is_frozen: c.is_frozen, is_dataclass: c.is_dataclass, is_ordered: c.is_ordered,
            match_args: c.match_args.clone(), unsafe_hash: c.unsafe_hash, dc_eq: c.dc_eq,
            abstract_methods: c.abstract_methods.clone(), abstract_stub_methods: c.abstract_stub_methods.clone(),
            tp_defaults: c.tp_defaults.iter().map(|d| d.as_ref().map(|t| map_type_rec(t, hook, enter_nominal))).collect(),
            tp_bounds: c.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| map_type_rec(b, hook, enter_nominal)).collect(), *c)).collect(),
            enum_members: c.enum_members.clone(), is_enum_flag: c.is_enum_flag, is_newtype: c.is_newtype,
        }),
        _ => ty.clone(),
    }
}

fn map_field(f: &FieldSpec, mut m: impl FnMut(&TType) -> TType) -> FieldSpec
{
    FieldSpec
    {
        name: f.name.clone(), ty: m(&f.ty), required: f.required, is_private: f.is_private,
        has_default: f.has_default, dc_init: f.dc_init, dc_kw_only: f.dc_kw_only,
        dc_compare: f.dc_compare, dc_init_only: f.dc_init_only, is_class_var: f.is_class_var,
    }
}

fn map_func(f: &FuncType, mut m: impl FnMut(&TType) -> TType) -> FuncType
{
    let params = f.params.iter().map(|p| ParamType::with_kind(p.name.clone(), m(&p.ty), p.has_default, p.kind)).collect();
    FuncType
    {
        params, ret: Box::new(m(&f.ret)), type_params: f.type_params.clone(),
        is_async: f.is_async, any_params: f.any_params, is_lru_wrapped: f.is_lru_wrapped,
        orderable_tps: f.orderable_tps.clone(),
        overloads: f.overloads.iter().map(|o| map_func_ref(o, &mut m)).collect(),
        param_spec: f.param_spec.clone(),
        tp_bounds: f.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| m(b)).collect(), *c)).collect(),
    }
}
fn map_func_ref(f: &FuncType, m: &mut impl FnMut(&TType) -> TType) -> FuncType
{
    let params = f.params.iter().map(|p| ParamType::with_kind(p.name.clone(), m(&p.ty), p.has_default, p.kind)).collect();
    FuncType { params, ret: Box::new(m(&f.ret)), type_params: f.type_params.clone(), is_async: f.is_async, any_params: f.any_params, is_lru_wrapped: f.is_lru_wrapped, orderable_tps: f.orderable_tps.clone(), overloads: f.overloads.iter().map(|o| map_func_ref(o, m)).collect(), param_spec: f.param_spec.clone(), tp_bounds: f.tp_bounds.iter().map(|(n, bs, c)| (n.clone(), bs.iter().map(|b| m(b)).collect(), *c)).collect() }
}
