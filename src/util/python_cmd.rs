//! Discovery of a working Python 3 interpreter shared across compiler layers.

use std::env;
use std::path::Path;
use std::process::Command;

/// Discovered Python 3 interpreter command and prefix arguments.
pub(crate) struct PythonCmd
{
    pub(crate) program: String,
    pub(crate) prefix_args: Vec<String>,
}

fn try_python(program: &str, prefix_args: &[&str]) -> Option<PythonCmd>
{
    let out = Command::new(program).args(prefix_args).arg("--version").output().ok()?;
    if !out.status.success() { return None; }
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !text.contains("Python ") { return None; }
    Some(PythonCmd
    {
        program: program.to_string(),
        prefix_args: prefix_args.iter().map(|s| (*s).to_string()).collect(),
    })
}

fn venv_python(root: &Path) -> Option<PythonCmd>
{
    let candidates = if cfg!(windows)
    {
        [root.join("Scripts").join("python.exe"), root.join("bin").join("python")]
    }
    else
    {
        [root.join("bin").join("python"), root.join("Scripts").join("python.exe")]
    };
    candidates.into_iter().filter(|p| p.is_file()).find_map(|p| try_python(&p.to_string_lossy(), &[]))
}

/// Locate a working Python 3 interpreter across env vars, venvs, and PATH.
pub(crate) fn find_python_command() -> Option<PythonCmd>
{
    if let Ok(c) = env::var("TYTHON_PYTHON")
    {
        if !c.is_empty() { if let Some(cmd) = try_python(&c, &[]) { return Some(cmd); } }
    }
    if let Ok(v) = env::var("VIRTUAL_ENV") { if let Some(cmd) = venv_python(Path::new(&v)) { return Some(cmd); } }
    if let Ok(cwd) = env::current_dir() { if let Some(cmd) = venv_python(&cwd.join(".venv")) { return Some(cmd); } }
    for cand in ["python3", "python"] { if let Some(cmd) = try_python(cand, &[]) { return Some(cmd); } }
    if cfg!(windows) { return try_python("py", &["-3"]); }
    None
}
