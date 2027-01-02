//! Built-in runtime object class descriptors (`slice`, `EllipsisType`).

use std::collections::BTreeSet;

use crate::types::typesys::{ClassType, FieldSpec, FuncType, ParamKind, ParamType, TType};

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
