//! Declaration binding, signature helpers, inheritance checking, decorators, and `@dataclass`.

pub(crate) mod base_bind;
pub mod binder;
pub(crate) mod dataclass;
pub(crate) mod dec_apply;
pub(crate) mod decl_bind;
pub(crate) mod decl_check;
pub(crate) mod gen_check;
pub(crate) mod inherit_check;
pub(crate) mod init_fields;
pub(crate) mod overload_bind;
pub(crate) mod sig;
