//! Cached built-in Python stdlib module stubs (`OnceLock`).

pub(crate) mod async_mod;
pub(crate) mod builder;
pub(crate) mod data_net;
pub(crate) mod io_os;
pub(crate) mod runtime;

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::analysis::modules::loader::ModuleExports;

const ALL_STDLIB_STUBS: &[&str] = &[
    "os.path", "os", "sys", "io", "pathlib", "json", "json.decoder", "tomllib", "csv", "subprocess",
    "re", "threading", "queue", "sqlite3", "collections.abc", "datetime",
    "math", "typing", "collections", "itertools", "functools", "dataclasses", "enum", "abc", "copy",
    "string", "time", "random", "hashlib", "base64", "struct", "tempfile", "shutil", "logging",
    "argparse", "urllib", "urllib.parse", "asyncio", "contextlib",
];

fn build_stdlib_module(module: &str) -> Option<ModuleExports>
{
    io_os::lookup_io_stdlib(module)
        .or_else(|| data_net::lookup_data_net_stdlib(module))
        .or_else(|| async_mod::lookup_async_stdlib(module))
        .or_else(|| runtime::lookup_runtime_stdlib(module))
}

/// Lookup a cached built-in stdlib module stub by dotted name.
pub(crate) fn lookup_stdlib_module(module: &str) -> Option<ModuleExports>
{
    static CACHE: OnceLock<HashMap<&'static str, ModuleExports>> = OnceLock::new();
    let map = CACHE.get_or_init(||
    {
        let mut out = HashMap::with_capacity(ALL_STDLIB_STUBS.len());
        for &name in ALL_STDLIB_STUBS
        {
            if let Some(exp) = build_stdlib_module(name) { out.insert(name, exp); }
        }
        out
    });
    map.get(module).cloned()
}
