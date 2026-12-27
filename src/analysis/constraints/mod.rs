//! Generic orderability constraint inference and transitive propagation (`#180`, `#235`).

pub(crate) mod orderable_infer;
pub(crate) mod orderable_prop;

pub(crate) use orderable_infer::{check_orderable_tps, infer_orderable_tps};
pub(crate) use orderable_prop::propagate_orderable_tps;
