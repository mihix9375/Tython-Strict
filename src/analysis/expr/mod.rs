//! Expression checking, calls, operators, methods, literals, comprehensions, and subscripts.

pub(crate) mod attr;
pub(crate) mod builtins_call;
pub(crate) mod builtins_helpers;
pub(crate) mod builtins_num;
pub(crate) mod call_args;
pub(crate) mod call_dispatch;
pub(crate) mod call_extra;
pub(crate) mod call_fresh;
pub mod calls;
pub mod check;
pub(crate) mod cmp;
pub(crate) mod comp;
pub(crate) mod dict_get;
pub(crate) mod dunders;
pub(crate) mod expected;
pub(crate) mod guard;
pub(crate) mod hof;
pub(crate) mod lambda;
pub mod literals;
pub(crate) mod methods_map;
pub(crate) mod methods_scalar;
pub(crate) mod methods_seq;
pub(crate) mod ops;
pub(crate) mod runtime_checks;
pub mod subscript;
pub(crate) mod union_lit;
