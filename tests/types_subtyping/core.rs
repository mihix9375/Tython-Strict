//! Core type system and subtyping rule tests.

use std::collections::{BTreeSet, HashMap};

use tython::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, LiteralVal, ParamKind, ParamType,
    PropertySpec, TType, TypedDictShape,
};
use tython::types::{format_type, is_assignable, narrow_none};

fn make_class(name: &str) -> ClassType
{
    ClassType
    {
        def_id: name.into(), name: name.into(), attrs: vec![], methods: vec![], bases: vec![], base_types: vec![],
        type_params: vec![], private_methods: BTreeSet::new(), properties: vec![],
        static_methods: BTreeSet::new(), class_methods: BTreeSet::new(), is_frozen: false,
        type_args: vec![], is_dataclass: false, is_ordered: false, match_args: None,
        unsafe_hash: false, dc_eq: true, abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(),
        tp_defaults: vec![], tp_bounds: vec![], enum_members: None, is_enum_flag: false, is_newtype: false,
    }
}

fn make_fn(params: Vec<ParamType>, ret: TType, is_async: bool) -> FuncType
{
    FuncType { params, ret: Box::new(ret), type_params: vec![], is_async, any_params: false, is_lru_wrapped: false, orderable_tps: vec![], overloads: vec![], param_spec: None, tp_bounds: vec![] }
}

#[test]
fn test_strict_bool_int_super_and_i128_literals()
{
    let env = HashMap::new();
    assert!(!is_assignable(&TType::bool(), &TType::int(), &env));
    assert!(!is_assignable(&TType::bool(), &TType::float(), &env));
    assert!(is_assignable(&TType::int(), &TType::float(), &env));
    assert!(is_assignable(&TType::int(), &TType::Unknown, &env));
    assert!(!is_assignable(&TType::Unknown, &TType::int(), &env));
    assert!(is_assignable(&TType::Never, &TType::str(), &env));
    assert!(!is_assignable(&TType::Literal(LiteralVal::Bool(true)), &TType::int(), &env));
    assert_eq!(format_type(&TType::Super("Child".into())), "super[Child]");
    assert!(is_assignable(&TType::Super("A".into()), &TType::Super("A".into()), &env));
    assert!(!is_assignable(&TType::Super("A".into()), &TType::Super("B".into()), &env));
    assert!(is_assignable(&TType::Super("A".into()), &TType::Unknown, &env));

    let big = TType::Literal(LiteralVal::Int(-9_223_372_036_854_775_808i128));
    assert_eq!(format_type(&big), "Literal[-9223372036854775808]");
    assert!(is_assignable(&big, &TType::int(), &env));
}

#[test]
fn test_union_narrow_none_and_format()
{
    let opt = make_union(vec![TType::str(), TType::none()]);
    assert_eq!(format_type(&opt), "str | None");
    assert_eq!(narrow_none(&opt, false), TType::str());
    assert_eq!(narrow_none(&opt, true), TType::none());
    assert_eq!(format_type(&TType::Range), "range");
    assert_eq!(format_type(&TType::Iterable(Box::new(TType::int()))), "Iterable[int]");
    assert_eq!(format_type(&TType::Iterator(Box::new(TType::str()))), "Iterator[str]");
    assert_eq!(format_type(&TType::DictView(Box::new(TType::str()))), "DictView[str]");
    assert_eq!(format_type(&TType::Awaitable(Box::new(TType::int()))), "Awaitable[int]");
    assert_eq!(format_type(&TType::Type(Box::new(TType::int()))), "type[int]");
}

#[test]
fn test_collections_awaitable_type_and_field_invariance()
{
    let env = HashMap::new();
    let iter_int = TType::Iterable(Box::new(TType::int()));
    let iter_float = TType::Iterable(Box::new(TType::float()));
    let list_int = TType::List(Box::new(TType::int()));
    assert!(is_assignable(&TType::Range, &iter_int, &env));
    assert!(is_assignable(&TType::Range, &iter_float, &env));
    assert!(!is_assignable(&TType::Range, &list_int, &env));
    assert!(is_assignable(&TType::Iterator(Box::new(TType::int())), &iter_float, &env));
    assert!(!is_assignable(&TType::Iterator(Box::new(TType::int())), &list_int, &env));
    assert!(is_assignable(&TType::DictView(Box::new(TType::int())), &iter_float, &env));
    assert!(!is_assignable(&TType::DictView(Box::new(TType::int())), &list_int, &env));
    assert!(is_assignable(&TType::bytes(), &iter_int, &env));
    assert!(is_assignable(&TType::str(), &TType::Iterable(Box::new(TType::str())), &env));
    assert!(is_assignable(&TType::Type(Box::new(TType::int())), &TType::Type(Box::new(TType::float())), &env));
    assert!(!is_assignable(&TType::Type(Box::new(TType::Class(make_class("A")))), &TType::Class(make_class("A")), &env));
    assert!(is_assignable(&TType::Awaitable(Box::new(TType::int())), &TType::Awaitable(Box::new(TType::float())), &env));

    let lit_shape = TType::TypedDict(TypedDictShape { name: None, fields: vec![FieldSpec::new("x", TType::int(), true, false)] });
    let named_int = TType::TypedDict(TypedDictShape { name: Some("A".into()), fields: vec![FieldSpec::new("x", TType::int(), true, false)] });
    let named_flt = TType::TypedDict(TypedDictShape { name: Some("B".into()), fields: vec![FieldSpec::new("x", TType::float(), true, false)] });
    let named_opt = TType::TypedDict(TypedDictShape { name: Some("C".into()), fields: vec![FieldSpec::new("x", TType::int(), true, false), FieldSpec::new("y", TType::str(), false, false)] });
    assert!(is_assignable(&lit_shape, &named_flt, &env));
    assert!(is_assignable(&lit_shape, &named_opt, &env));
    assert!(!is_assignable(&named_int, &named_flt, &env));
    assert!(!is_assignable(&named_int, &named_opt, &env));
}

#[test]
fn test_func_assignable_param_kinds_and_async()
{
    let env = HashMap::new();
    let f = |ps, ret| TType::Func(make_fn(ps, ret, false));
    let pos_only_x = f(vec![ParamType::with_kind("x", TType::int(), false, ParamKind::PosOnly)], TType::int());
    let pos_kw_x = f(vec![ParamType::new("x", TType::int(), false)], TType::int());
    let pos_kw_y = f(vec![ParamType::new("y", TType::int(), false)], TType::int());
    let kw_only_x = f(vec![ParamType::with_kind("x", TType::int(), false, ParamKind::KwOnly)], TType::int());
    let var_kw = f(vec![
        ParamType::with_kind("args", TType::float(), false, ParamKind::VarArgs),
        ParamType::with_kind("kwargs", TType::float(), false, ParamKind::KwArgs),
    ], TType::int());

    assert!(is_assignable(&pos_kw_x, &pos_only_x, &env));
    assert!(is_assignable(&pos_kw_y, &pos_only_x, &env));
    assert!(!is_assignable(&pos_only_x, &pos_kw_x, &env));
    assert!(!is_assignable(&pos_kw_y, &pos_kw_x, &env));
    assert!(is_assignable(&pos_kw_x, &kw_only_x, &env));
    assert!(!is_assignable(&kw_only_x, &pos_kw_x, &env));
    assert!(is_assignable(&var_kw, &pos_kw_x, &env));

    let async_int = TType::Func(make_fn(vec![], TType::int(), true));
    let sync_int = TType::Func(make_fn(vec![], TType::int(), false));
    let sync_aw_flt = TType::Func(make_fn(vec![], TType::Awaitable(Box::new(TType::float())), false));
    assert!(!is_assignable(&async_int, &sync_int, &env));
    assert!(!is_assignable(&sync_int, &async_int, &env));
    assert!(is_assignable(&async_int, &sync_aw_flt, &env));
}

#[test]
fn test_mro_diamond_base_types_property_and_static_method()
{
    let mut a = make_class("A");
    a.attrs.push(FieldSpec::new("val", TType::int(), true, false));
    let mut b = make_class("B");
    b.bases.push("A".into());
    b.attrs.push(FieldSpec::new("val", TType::str(), true, false));
    let mut c = make_class("C");
    c.bases.push("A".into());
    let mut d = make_class("D");
    d.bases = vec!["B".into(), "C".into()];

    let mut env = HashMap::new();
    env.insert("A".into(), TType::Class(a));
    env.insert("B".into(), TType::Class(b));
    env.insert("C".into(), TType::Class(c));
    let str_iface = InterfaceType { name: "HasStr".into(), attrs: vec![FieldSpec::new("val", TType::str(), true, false)], methods: vec![], type_params: vec![], tp_defaults: vec![], tp_bounds: vec![] };
    assert!(is_assignable(&TType::Class(d), &TType::Interface(str_iface.clone()), &env));

    let mut gen_base = make_class("Box");
    gen_base.attrs.push(FieldSpec::with_default("val", TType::str(), true, false, true));
    let mut sub_gen = make_class("StrBox");
    sub_gen.base_types.push(TType::Class(gen_base));
    assert!(is_assignable(&TType::Class(sub_gen), &TType::Interface(str_iface.clone()), &env));

    let mut ro_prop_cls = make_class("ReadOnlyPropCls");
    ro_prop_cls.properties.push(PropertySpec { name: "val".into(), ty: TType::str(), has_setter: false, setter_ty: None, is_private: false });
    let (pub_fields, _) = tython::types::struct_sub::collect_public_members(&TType::Class(ro_prop_cls.clone()), &env, &mut std::collections::BTreeSet::new());
    assert!(pub_fields.iter().any(|f| f.name == "val"));
    assert!(!is_assignable(&TType::Class(ro_prop_cls), &TType::Interface(str_iface.clone()), &env));

    let mut rw_prop_cls = make_class("ReadWritePropCls");
    rw_prop_cls.properties.push(PropertySpec { name: "val".into(), ty: TType::str(), has_setter: true, setter_ty: Some(TType::str()), is_private: false });
    assert!(is_assignable(&TType::Class(rw_prop_cls), &TType::Interface(str_iface), &env));

    let mut stat_cls = make_class("StatCls");
    stat_cls.methods.push(("run".into(), make_fn(vec![ParamType::new("self", TType::int(), false)], TType::int(), false)));
    stat_cls.static_methods.insert("run".into());
    let run_iface = InterfaceType
    {
        name: "Runner".into(), attrs: vec![],
        methods: vec![("run".into(), make_fn(vec![ParamType::new("self", TType::Unknown, false), ParamType::new("self", TType::int(), false)], TType::int(), false))],
        type_params: vec![], tp_defaults: vec![], tp_bounds: vec![],
    };
    assert!(is_assignable(&TType::Class(stat_cls), &TType::Interface(run_iface), &env));
}
