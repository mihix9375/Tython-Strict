//! Mechanism test suite: binder, scope, visibility, inheritance, `__init__` flow, dep-order, and dataclasses.

mod common;
#[path = "decls_classes/binder_privacy.rs"]
mod binder_privacy;
#[path = "decls_classes/branch_classes_271.rs"]
mod branch_classes_271;
#[path = "decls_classes/dataclass.rs"]
mod dataclass;
#[path = "decls_classes/init_dep_order.rs"]
mod init_dep_order;
