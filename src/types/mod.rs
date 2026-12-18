//! Static type representation and subtyping rules for Tython.

pub mod format;
pub mod struct_sub;
pub mod subtyping;
pub mod typesys;

pub use format::format_type;
pub use subtyping::{is_assignable, narrow_none, resolve_type};
pub use typesys::{
    ClassType, FieldSpec, FuncType, InterfaceType, LiteralVal, ModuleType, ParamType, Primitive,
    TType, TypedDictShape,
};
