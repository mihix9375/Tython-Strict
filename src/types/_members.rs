//! Composite member, parameter, property, callable, interface, class, and module types.

use std::collections::BTreeSet;

use crate::types::typesys::TType;

/// Field or attribute descriptor on shapes, interfaces, and classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec
{
    pub name: String,
    pub ty: TType,
    pub required: bool,
    pub is_private: bool,
    pub has_default: bool,
    pub dc_init: bool,
    pub dc_kw_only: Option<bool>,
    pub dc_compare: bool,
    pub dc_init_only: bool,
    pub is_class_var: bool,
}

impl FieldSpec
{
    /// Construct a field spec (`has_default` defaults to `false`).
    pub fn new(name: impl Into<String>, ty: TType, required: bool, is_private: bool) -> Self
    {
        Self { name: name.into(), ty, required, is_private, has_default: false, dc_init: true, dc_kw_only: None, dc_compare: true, dc_init_only: false, is_class_var: false }
    }

    /// Construct a field spec with an explicit `has_default` flag.
    pub fn with_default(
        name: impl Into<String>,
        ty: TType,
        required: bool,
        is_private: bool,
        has_default: bool,
    ) -> Self
    {
        Self { name: name.into(), ty, required, is_private, has_default, dc_init: true, dc_kw_only: None, dc_compare: true, dc_init_only: false, is_class_var: false }
    }
}

/// Structural dictionary shape corresponding to `typing.TypedDict`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedDictShape
{
    pub name: Option<String>,
    pub fields: Vec<FieldSpec>,
}

/// Calling-convention kind of a function or method parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind
{
    PosOnly,
    PosOrKw,
    VarArgs,
    KwOnly,
    KwArgs,
}

/// Function parameter type element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamType
{
    pub name: String,
    pub ty: TType,
    pub has_default: bool,
    pub kind: ParamKind,
}

impl ParamType
{
    /// Construct a standard positional-or-keyword parameter.
    pub fn new(name: impl Into<String>, ty: TType, has_default: bool) -> Self
    {
        Self { name: name.into(), ty, has_default, kind: ParamKind::PosOrKw }
    }

    /// Construct a parameter with an explicit `ParamKind`.
    pub fn with_kind(
        name: impl Into<String>,
        ty: TType,
        has_default: bool,
        kind: ParamKind,
    ) -> Self
    {
        Self { name: name.into(), ty, has_default, kind }
    }
}

/// Class `@property` descriptor with optional setter type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertySpec
{
    pub name: String,
    pub ty: TType,
    pub has_setter: bool,
    pub setter_ty: Option<TType>,
    pub is_private: bool,
}

/// Callable signature with optional generic type parameters and async marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncType
{
    pub params: Vec<ParamType>,
    pub ret: Box<TType>,
    pub type_params: Vec<String>,
    pub is_async: bool,
    pub any_params: bool,
    pub is_lru_wrapped: bool,
    pub orderable_tps: Vec<String>,
    pub overloads: Vec<FuncType>,
    pub param_spec: Option<String>,
    pub tp_bounds: Vec<(String, Vec<TType>, bool)>,
}

impl FuncType
{
    /// Construct a plain non-generic `FuncType` with default optional metadata.
    pub fn simple(params: Vec<ParamType>, ret: TType) -> Self
    {
        Self { params, ret: Box::new(ret), type_params: Vec::new(), is_async: false, any_params: false, is_lru_wrapped: false, orderable_tps: Vec::new(), overloads: Vec::new(), param_spec: None, tp_bounds: Vec::new() }
    }
}

/// Structural object interface corresponding to `typing.Protocol`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceType
{
    pub name: String,
    pub attrs: Vec<FieldSpec>,
    pub methods: Vec<(String, FuncType)>,
    pub type_params: Vec<String>,
    pub tp_defaults: Vec<Option<TType>>,
    pub tp_bounds: Vec<(String, Vec<TType>, bool)>,
}

/// Nominal class type with attributes, methods, properties, bases, and modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassType
{
    pub def_id: String,
    pub name: String,
    pub attrs: Vec<FieldSpec>,
    pub methods: Vec<(String, FuncType)>,
    pub bases: Vec<String>,
    pub base_types: Vec<TType>,
    pub type_params: Vec<String>,
    pub type_args: Vec<TType>,
    pub private_methods: BTreeSet<String>,
    pub properties: Vec<PropertySpec>,
    pub static_methods: BTreeSet<String>,
    pub class_methods: BTreeSet<String>,
    pub is_frozen: bool,
    pub is_dataclass: bool,
    pub is_ordered: bool,
    pub match_args: Option<Vec<String>>,
    pub unsafe_hash: bool,
    pub dc_eq: bool,
    pub abstract_methods: BTreeSet<String>,
    pub abstract_stub_methods: BTreeSet<String>,
    pub tp_defaults: Vec<Option<TType>>,
    pub tp_bounds: Vec<(String, Vec<TType>, bool)>,
    pub enum_members: Option<Vec<String>>,
    pub is_enum_flag: bool,
    pub is_newtype: bool,
}

/// Imported module namespace exposing public symbols and types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleType
{
    pub name: String,
    pub members: Vec<(String, TType)>,
    pub types: Vec<(String, TType)>,
    pub private_names: BTreeSet<String>,
}
