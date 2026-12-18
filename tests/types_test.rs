//! Unit and integration tests for Tython type system and subtyping rules.

use std::collections::{BTreeSet, HashMap};

use tython::types::typesys::{
    make_union, ClassType, FieldSpec, FuncType, InterfaceType, LiteralVal, ParamType, TType,
    TypedDictShape,
};
use tython::types::{format_type, is_assignable, narrow_none};

#[test]
fn test_strict_bool_int_and_unknown_isolation()
{
    let env = HashMap::new();
    assert!(!is_assignable(&TType::bool(), &TType::int(), &env));
    assert!(!is_assignable(&TType::bool(), &TType::float(), &env));
    assert!(is_assignable(&TType::int(), &TType::float(), &env));
    assert!(is_assignable(&TType::int(), &TType::Unknown, &env));
    assert!(!is_assignable(&TType::Unknown, &TType::int(), &env));
    assert!(is_assignable(&TType::Never, &TType::str(), &env));
    assert!(!is_assignable(
        &TType::Literal(LiteralVal::Bool(true)),
        &TType::int(),
        &env
    ));
}

#[test]
fn test_union_narrow_none_and_format()
{
    let opt = make_union(vec![TType::str(), TType::none()]);
    assert_eq!(format_type(&opt), "str | None");
    assert_eq!(narrow_none(&opt, false), TType::str());
    assert_eq!(narrow_none(&opt, true), TType::none());
}

#[test]
fn test_interface_excludes_private_members()
{
    let env = HashMap::new();
    let iface = InterfaceType
    {
        name: "Named".into(),
        attrs: vec![FieldSpec::new("name", TType::str(), true, false)],
        methods: vec![],
        type_params: vec![],
    };
    let pub_cls = ClassType
    {
        name: "PubUser".into(),
        attrs: vec![FieldSpec::new("name", TType::str(), true, false)],
        methods: vec![],
        bases: vec![],
        type_params: vec![],
        private_methods: BTreeSet::new(),
    };
    let priv_cls = ClassType
    {
        name: "PrivUser".into(),
        attrs: vec![FieldSpec::new("name", TType::str(), true, true)],
        methods: vec![],
        bases: vec![],
        type_params: vec![],
        private_methods: BTreeSet::new(),
    };
    assert!(is_assignable(&TType::Class(pub_cls), &TType::Interface(iface.clone()), &env));
    assert!(!is_assignable(&TType::Class(priv_cls), &TType::Interface(iface), &env));

    let shape = TypedDictShape
    {
        name: None,
        fields: vec![
            FieldSpec::new("id", TType::int(), true, false),
            FieldSpec::new("opt", TType::str(), false, false),
        ],
    };
    assert_eq!(format_type(&TType::TypedDict(shape)), "{ \"id\": int, \"opt\"?: str }");

    let fn_t = FuncType
    {
        params: vec![ParamType { name: "x".into(), ty: TType::int(), has_default: false }],
        ret: Box::new(TType::bool()),
        type_params: vec![],
    };
    assert_eq!(format_type(&TType::Func(fn_t)), "Callable[[int], bool]");
}
