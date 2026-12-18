//! Core static type algebraic data types for Tython.

use std::collections::BTreeSet;

/// Built-in primitive types with strict bool/int separation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Primitive
{
    Int,
    Float,
    Str,
    Bool,
    Bytes,
    None,
}

/// Singleton literal values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LiteralVal
{
    Bool(bool),
    Int(i64),
    Str(String),
}

/// Field or attribute descriptor on shapes, interfaces, and classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec
{
    pub name: String,
    pub ty: TType,
    pub required: bool,
    pub is_private: bool,
}

impl FieldSpec
{
    /// Construct a public field spec.
    pub fn new(name: impl Into<String>, ty: TType, required: bool, is_private: bool) -> Self
    {
        Self { name: name.into(), ty, required, is_private }
    }
}

/// Structural dictionary shape corresponding to `typing.TypedDict`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedDictShape
{
    pub name: Option<String>,
    pub fields: Vec<FieldSpec>,
}

/// Function parameter type element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamType
{
    pub name: String,
    pub ty: TType,
    pub has_default: bool,
}

/// Callable signature with optional generic type parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncType
{
    pub params: Vec<ParamType>,
    pub ret: Box<TType>,
    pub type_params: Vec<String>,
}

/// Structural object interface corresponding to `typing.Protocol`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceType
{
    pub name: String,
    pub attrs: Vec<FieldSpec>,
    pub methods: Vec<(String, FuncType)>,
    pub type_params: Vec<String>,
}

/// Nominal class type with attributes, methods, base names, and private method set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassType
{
    pub name: String,
    pub attrs: Vec<FieldSpec>,
    pub methods: Vec<(String, FuncType)>,
    pub bases: Vec<String>,
    pub type_params: Vec<String>,
    pub private_methods: BTreeSet<String>,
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

/// Algebraic static type representation for Tython.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TType
{
    Primitive(Primitive),
    Unknown,
    Never,
    Literal(LiteralVal),
    TypeVar
    {
        name: String,
        bound: Option<Box<TType>>,
    },
    TypeRef(String),
    List(Box<TType>),
    Set(Box<TType>),
    Dict(Box<TType>, Box<TType>),
    Tuple
    {
        elems: Vec<TType>,
        variadic: bool,
    },
    Union(Vec<TType>),
    TypedDict(TypedDictShape),
    Func(FuncType),
    Interface(InterfaceType),
    Class(ClassType),
    Module(ModuleType),
}

impl TType
{
    pub fn int() -> Self { Self::Primitive(Primitive::Int) }
    pub fn float() -> Self { Self::Primitive(Primitive::Float) }
    pub fn str() -> Self { Self::Primitive(Primitive::Str) }
    pub fn bool() -> Self { Self::Primitive(Primitive::Bool) }
    pub fn bytes() -> Self { Self::Primitive(Primitive::Bytes) }
    pub fn none() -> Self { Self::Primitive(Primitive::None) }
}

/// Construct a normalized union, flattening nested unions and dropping `Never`.
pub fn make_union(items: Vec<TType>) -> TType
{
    let mut flat: Vec<TType> = Vec::new();
    for item in items
    {
        match item
        {
            TType::Never => {}
            TType::Union(sub) =>
            {
                for m in sub
                {
                    if !flat.contains(&m) { flat.push(m); }
                }
            }
            other =>
            {
                if !flat.contains(&other) { flat.push(other); }
            }
        }
    }
    if flat.is_empty() { return TType::Never; }
    if flat.len() == 1 { return flat.into_iter().next().unwrap_or(TType::Never); }
    TType::Union(flat)
}
