//! Mechanism test suite: multi-module imports, packages, .pyi stubs, and stdlib stub invariants.

mod common;
#[path = "modules_imports/core.rs"]
mod core;
#[path = "modules_imports/nominal_265_266.rs"]
mod nominal_265_266;
#[path = "modules_imports/packages_pyi.rs"]
mod packages_pyi;
#[path = "modules_imports/pyi_compat_288.rs"]
mod pyi_compat_288;
#[path = "modules_imports/pyi_fidelity_290_294.rs"]
mod pyi_fidelity_290_294;
#[path = "modules_imports/stdlib_stubs.rs"]
mod stdlib_stubs;
