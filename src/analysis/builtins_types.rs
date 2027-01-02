//! Built-in runtime object class descriptors (`slice`, `EllipsisType`).

use std::collections::BTreeSet;

use crate::types::typesys::{make_union, ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType};

fn empty_cls(name: &str, attrs: Vec<FieldSpec>, methods: Vec<(&str, FuncType)>) -> TType
{
    TType::Class(ClassType
    {
        def_id: format!("builtin::{name}"), name: name.to_string(), attrs,
        methods: methods.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        bases: Vec::new(), base_types: Vec::new(), type_params: Vec::new(), type_args: Vec::new(),
        private_methods: BTreeSet::new(), properties: Vec::new(), static_methods: BTreeSet::new(),
        class_methods: BTreeSet::new(), is_frozen: true, is_dataclass: false, is_ordered: false,
        match_args: None, unsafe_hash: false, dc_eq: true, abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(),
        tp_defaults: Vec::new(), tp_bounds: Vec::new(), enum_members: None, is_enum_flag: false, is_newtype: false,
    })
}

/// Built-in `slice` class type (`start`, `stop`, `step`, `indices(length)`).
pub fn slice_class_type() -> TType
{
    let sp = ParamType::new("self", TType::Unknown, false);
    let init = FuncType::simple(vec![sp.clone(), ParamType::with_kind("args", TType::Unknown, true, ParamKind::VarArgs)], TType::none());
    let indices = FuncType::simple(vec![sp, ParamType::new("length", TType::int(), false)], TType::Tuple { elems: vec![TType::int(), TType::int(), TType::int()], variadic: false });
    empty_cls("slice", vec![
        FieldSpec::new("start", TType::Unknown, true, false),
        FieldSpec::new("stop", TType::Unknown, true, false),
        FieldSpec::new("step", TType::Unknown, true, false),
    ], vec![("__init__", init), ("indices", indices)])
}

/// Built-in `EllipsisType` returned by `...` and `Ellipsis`.
pub fn ellipsis_class_type() -> TType
{
    empty_cls("EllipsisType", Vec::new(), Vec::new())
}

/// Construct `BaseExceptionGroup[elem]` / `ExceptionGroup[elem]` with `message`, `exceptions`, `subgroup`, `split`, `derive`.
pub fn exception_group_type(name: &str, elem: TType) -> TType { mk_exc_group(name, elem, false) }

pub(crate) fn mk_exc_group(name: &str, elem: TType, generic: bool) -> TType
{
    let sp = ParamType::new("self", TType::Unknown, false);
    let eg_ret = if generic { TType::TypeRef(format!("builtin::{name}")) } else { TType::GenericRef(Box::new((format!("builtin::{name}"), vec![elem.clone()]))) };
    let opt_eg = make_union(vec![eg_ret.clone(), TType::none()]);
    let seq_e = TType::Sequence(Box::new(elem.clone()));
    let init = FuncType::simple(vec![sp.clone(), ParamType::new("message", TType::str(), false), ParamType::new("exceptions", seq_e.clone(), false)], TType::none());
    let (bases, base_types) = if name == "ExceptionGroup"
    { (vec!["BaseExceptionGroup".to_string()], vec![mk_exc_group("BaseExceptionGroup", elem.clone(), generic)]) }
    else { (vec!["BaseException".to_string()], vec![crate::analysis::builtins::exception_class_type("BaseException")]) };
    let attrs = vec![
        FieldSpec::new("args", TType::Tuple { elems: vec![TType::Unknown], variadic: true }, true, false),
        FieldSpec::new("message", TType::str(), true, false),
        FieldSpec::new("exceptions", TType::Tuple { elems: vec![elem.clone()], variadic: true }, true, false),
    ];
    let methods = vec![
        ("__init__".to_string(), init),
        ("subgroup".to_string(), FuncType::simple(vec![sp.clone(), ParamType::new("condition", TType::Unknown, false)], opt_eg.clone())),
        ("split".to_string(), FuncType::simple(vec![sp.clone(), ParamType::new("condition", TType::Unknown, false)], TType::Tuple { elems: vec![opt_eg.clone(), opt_eg], variadic: false })),
        ("derive".to_string(), FuncType::simple(vec![sp, ParamType::new("excs", seq_e, false)], eg_ret)),
    ];
    TType::Class(ClassType
    {
        def_id: format!("builtin::{name}"), name: name.to_string(), attrs, methods, bases, base_types,
        type_params: if generic { vec!["E".into()] } else { Vec::new() }, type_args: if generic { Vec::new() } else { vec![elem] },
        private_methods: BTreeSet::new(), properties: Vec::new(), static_methods: BTreeSet::new(), class_methods: BTreeSet::new(),
        is_frozen: false, is_dataclass: false, is_ordered: false, match_args: None, unsafe_hash: false, dc_eq: true,
        abstract_methods: BTreeSet::new(), abstract_stub_methods: BTreeSet::new(), tp_defaults: Vec::new(), tp_bounds: Vec::new(),
        enum_members: None, is_enum_flag: false, is_newtype: false,
    })
}
