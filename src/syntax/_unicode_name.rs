//! Validation of Python `\N{NAME}` Unicode character escapes (`#174`).

use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use crate::cli::_fs_run::find_python_command;

static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

/// Return `true` if `name` is accepted by CPython's `\N{...}` string escape decoder.
pub(crate) fn is_valid_unicode_name(name: &str) -> bool
{
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
    {
        return false;
    }
    let key = name.to_ascii_uppercase();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
    {
        if let Some(&cached) = guard.get(&key) { return cached; }
    }
    let valid = probe_python_unicode_name(name).unwrap_or(true);
    if let Ok(mut guard) = cache.lock() { guard.insert(key, valid); }
    valid
}

fn probe_python_unicode_name(name: &str) -> Option<bool>
{
    let py = find_python_command()?;
    let script = "import codecs, sys; codecs.unicode_escape_decode(chr(92)+chr(78)+chr(123)+sys.argv[1]+chr(125))";
    let out = Command::new(&py.program)
        .args(&py.prefix_args)
        .arg("-c")
        .arg(script)
        .arg(name)
        .output()
        .ok()?;
    Some(out.status.success())
}
