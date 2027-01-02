//! Mechanism test suite: binder, scope, visibility, inheritance, `__init__` flow, dep-order, and dataclasses.

mod common;
#[path = "decls_classes/binder_privacy.rs"]
mod binder_privacy;
#[path = "decls_classes/branch_classes_271.rs"]
mod branch_classes_271;
#[path = "decls_classes/branch_inherit_274_275.rs"]
mod branch_inherit_274_275;
#[path = "decls_classes/dataclass.rs"]
mod dataclass;
#[path = "decls_classes/enum_typing_282_286.rs"]
mod enum_typing_282_286;
#[path = "decls_classes/enum_namedtuple_300.rs"]
mod enum_namedtuple_300;
#[path = "decls_classes/init_abstract_classbody_292_302_303.rs"]
mod init_abstract_classbody_292_302_303;
#[path = "decls_classes/init_dep_order.rs"]
mod init_dep_order;
