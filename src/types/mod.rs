//! Static type representation and subtyping rules for Tython.

mod _collection_sub;
mod _func_sub;
mod _members;
pub mod format;
pub mod mro;
pub mod protocols;
pub mod query;
pub mod struct_sub;
pub mod subst;
pub mod subtyping;
pub mod typesys;
pub mod unfold;

pub use format::format_type;
pub use subtyping::{is_assignable, narrow_none, resolve_type};
pub use typesys::{
    display_type_ref, is_internal_type_key, ClassType, FieldSpec, FuncType, InterfaceType,
    LiteralVal, ModuleType, ParamKind, ParamType, Primitive, PropertySpec, TType, TypedDictShape,
};
