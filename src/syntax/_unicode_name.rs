//! Validation of Python `\N{NAME}` Unicode character escapes (`#174`, `#178`).

use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::util::python_cmd::find_python_command;

static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

fn cache_map() -> &'static Mutex<HashMap<String, bool>>
{
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_plausible_name(name: &str) -> bool
{
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
}

/// Pre-validate all distinct `\N{NAME}` escapes in `source` with one Python call (`#178`).
pub(crate) fn prewarm_unicode_names(source: &str)
{
    if !source.contains("\\N{") { return; }
    let mut found: BTreeSet<String> = BTreeSet::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len()
    {
        if bytes[i] == b'\\' && bytes[i + 1] == b'N' && bytes[i + 2] == b'{'
        {
            let start = i + 3;
            if let Some(rel_end) = source[start..].find('}')
            {
                let name = &source[start..start + rel_end];
                if is_plausible_name(name) { found.insert(name.to_ascii_uppercase()); }
                i = start + rel_end + 1;
                continue;
            }
        }
        i += 1;
    }
    if found.is_empty() { return; }
    let missing: Vec<String> = match cache_map().lock()
    {
        Ok(guard) => found.into_iter().filter(|k| !guard.contains_key(k)).collect(),
        Err(_) => return,
    };
    if missing.is_empty() { return; }
    if let Some(results) = probe_batch(&missing)
    {
        if let Ok(mut guard) = cache_map().lock()
        {
            for (k, v) in missing.into_iter().zip(results) { guard.insert(k, v); }
        }
    }
}

/// Return `true` if `name` is accepted by CPython's `\N{...}` string escape decoder.
pub(crate) fn is_valid_unicode_name(name: &str) -> bool
{
    if !is_plausible_name(name) { return false; }
    let key = name.to_ascii_uppercase();
    if let Ok(guard) = cache_map().lock()
    {
        if let Some(&cached) = guard.get(&key) { return cached; }
    }
    let valid = probe_batch(std::slice::from_ref(&key)).and_then(|v| v.into_iter().next()).unwrap_or(true);
    if let Ok(mut guard) = cache_map().lock() { guard.insert(key, valid); }
    valid
}

fn probe_batch(names: &[String]) -> Option<Vec<bool>>
{
    let py = find_python_command()?;
    let script = concat!(
        "import codecs, sys\n",
        "for raw in sys.stdin:\n",
        "    n = raw.rstrip('\\r\\n')\n",
        "    try:\n",
        "        codecs.unicode_escape_decode('\\\\N{' + n + '}')\n",
        "        print('1')\n",
        "    except Exception:\n",
        "        print('0')\n",
    );
    let mut child = Command::new(&py.program)
        .args(&py.prefix_args)
        .arg("-c")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take()
    {
        let payload = names.join("\n") + "\n";
        let _ = stdin.write_all(payload.as_bytes());
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() { return None; }
    let flags: Vec<bool> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim() == "1")
        .collect();
    if flags.len() == names.len() { Some(flags) } else { None }
}
