//! Core static type algebraic data types for Tython.

pub use crate::types::_members::{
    ClassType, FieldSpec, FuncType, InterfaceType, ModuleType, ParamKind, ParamType, PropertySpec,
    TypedDictShape,
};

/// Built-in primitive types with strict bool/int separation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Primitive
{
    Int,
    Float,
    Complex,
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
    Int(i128),
    Str(String),
    Bytes(String),
}

/// Algebraic static type representation for Tython.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TType
{
    Primitive(Primitive),
    Unknown,
    Never,
    Error,
    Literal(LiteralVal),
    TypeVar
    {
        name: String,
        bound: Option<Box<TType>>,
    },
    TypeRef(String),
    GenericRef(Box<(String, Vec<TType>)>),
    List(Box<TType>),
    Set(Box<TType>),
    Dict(Box<TType>, Box<TType>),
    Sequence(Box<TType>),
    Mapping(Box<(TType, TType)>),
    Range,
    Iterable(Box<TType>),
    Iterator(Box<TType>),
    AsyncIterable(Box<TType>),
    AsyncIterator(Box<TType>),
    Generator(Box<(TType, TType, TType)>),
    AsyncGenerator(Box<(TType, TType)>),
    DictView(Box<TType>),
    Awaitable(Box<TType>),
    TypeGuard(Box<TType>),
    TypeIs(Box<TType>),
    Type(Box<TType>),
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
    Super(String),
}

impl TType
{
    pub fn int() -> Self { Self::Primitive(Primitive::Int) }
    pub fn float() -> Self { Self::Primitive(Primitive::Float) }
    pub fn complex() -> Self { Self::Primitive(Primitive::Complex) }
    pub fn str() -> Self { Self::Primitive(Primitive::Str) }
    pub fn bool() -> Self { Self::Primitive(Primitive::Bool) }
    pub fn bytes() -> Self { Self::Primitive(Primitive::Bytes) }
    pub fn none() -> Self { Self::Primitive(Primitive::None) }
}

/// Return `true` if `key` is an internal canonical type key (`file#line:col:Name` or `ns::Name`).
pub fn is_internal_type_key(key: &str) -> bool { key.contains('#') || key.contains("::") }

/// Strip internal canonical prefix from a type key for human-readable diagnostics.
pub fn display_type_ref(raw: &str) -> &str
{
    if !is_internal_type_key(raw) { return raw; }
    raw.rsplit_once("::").map(|(_, n)| n)
        .or_else(|| raw.rsplit_once('#').and_then(|(_, rest)| rest.rsplit_once(':').map(|(_, n)| n)))
        .unwrap_or(raw)
}

/// Construct a normalized union, flattening nested unions and dropping `Never`.
pub fn make_union(items: Vec<TType>) -> TType
{
    if items.iter().any(|i| matches!(i, TType::Error)) { return TType::Error; }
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
