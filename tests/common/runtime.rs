//! Cached Python/ruff discovery and CLI/codegen execution helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use tython::analysis::checker::{check_source, CheckResult};
use tython::codegen::{emit_pyi, emit_python};

use crate::common::workspace::TempDir;

static PY_BIN: OnceLock<(String, Vec<&'static str>)> = OnceLock::new();
static RUFF_BIN: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn find_python() -> (String, Vec<&'static str>)
{
    PY_BIN.get_or_init(||
    {
        if let Ok(p) = std::env::var("TYTHON_PYTHON")
        {
            if !p.is_empty() { return (p, vec![]); }
        }
        let venv = if cfg!(windows) { Path::new(".venv/Scripts/python.exe") } else { Path::new(".venv/bin/python") };
        if venv.is_file() { return (venv.to_string_lossy().into_owned(), vec![]); }
        for cand in ["python3", "python"]
        {
            if Command::new(cand).arg("--version").output().is_ok_and(|o| o.status.success()) { return (cand.into(), vec![]); }
        }
        if cfg!(windows) && Command::new("py").args(["-3", "--version"]).output().is_ok_and(|o| o.status.success())
        {
            return ("py".into(), vec!["-3"]);
        }
        panic!("Python 3 interpreter not found");
    }).clone()
}

pub fn abs_python() -> PathBuf
{
    let (p, _) = find_python();
    fs::canonicalize(&p).unwrap_or_else(|_| PathBuf::from(p))
}

pub fn find_ruff() -> Option<PathBuf>
{
    RUFF_BIN.get_or_init(||
    {
        let venv_ruff = if cfg!(windows) { Path::new(".venv/Scripts/ruff.exe") } else { Path::new(".venv/bin/ruff") };
        if venv_ruff.is_file() { return Some(venv_ruff.to_path_buf()); }
        Command::new("ruff").arg("--version").output().ok().filter(|o| o.status.success()).map(|_| PathBuf::from("ruff"))
    }).clone()
}

pub fn ruff_check(file: &Path)
{
    let Some(bin) = find_ruff() else { return; };
    let out = Command::new(bin).arg("check").arg(file).output().expect("run ruff");
    assert!(
        out.status.success(),
        "ruff failed for {}:\n{}{}",
        file.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

pub fn run_py_code(dir: &Path, script: &str, extra_pypath: Option<&str>)
{
    let (py_prog, prefix) = find_python();
    let mut cmd = Command::new(py_prog);
    cmd.args(prefix).arg("-c").arg(script).current_dir(dir);
    if let Some(pp) = extra_pypath { cmd.env("PYTHONPATH", pp); }
    let out = cmd.output().expect("run python");
    assert!(out.status.success(), "python failed:\n{}", String::from_utf8_lossy(&out.stderr));
}

pub fn run_tython(bin: &str, args: &[&str], cwd: Option<&Path>) -> Output
{
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(dir) = cwd { cmd.current_dir(dir); }
    cmd.output().expect("run tython")
}

pub fn run_tython_with_py(bin: &str, args: &[&str], cwd: &Path, extra_pypath: Option<&Path>) -> Output
{
    let mut cmd = Command::new(bin);
    cmd.args(args).current_dir(cwd).env("TYTHON_PYTHON", abs_python());
    if let Some(pp) = extra_pypath { cmd.env("PYTHONPATH", pp); }
    cmd.output().expect("run tython")
}

fn run_checked_py(tag: &str, src: &str, expected: &[&str], with_ruff: bool) -> CheckResult
{
    let res = check_source(src, &format!("{tag}.typy"));
    assert!(res.diagnostics.is_empty(), "{tag} errors: {:?}", res.diagnostics);
    let py = emit_python(&res, true);
    let pyi = emit_pyi(&res);
    let tmp = TempDir::new(tag);
    let py_p = tmp.write("mod_test.py", &py);
    let pyi_p = tmp.write("mod_test.pyi", &pyi);
    if with_ruff
    {
        ruff_check(&py_p);
        ruff_check(&pyi_p);
    }
    let (prog, pfx) = find_python();
    let out = Command::new(prog).args(pfx).arg(&py_p).current_dir(&tmp.0).output().expect("run py");
    assert!(out.status.success(), "{tag} python runtime error:\n{}\n--- code ---\n{py}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    for exp in expected { assert!(stdout.contains(exp), "{tag} missing '{exp}' in stdout: {stdout:?}"); }
    res
}

pub fn assert_ok_run(tag: &str, src: &str, expected: &[&str]) -> CheckResult { run_checked_py(tag, src, expected, true) }
pub fn assert_ok_run_no_ruff(tag: &str, src: &str, expected: &[&str]) -> CheckResult { run_checked_py(tag, src, expected, false) }

pub fn build_and_ruff(tag: &str, src: &str, rel_name: &str) -> (TempDir, PathBuf, PathBuf)
{
    let res = check_source(src, &format!("{rel_name}.typy"));
    assert!(res.diagnostics.is_empty(), "{tag} errors: {:?}", res.diagnostics);
    let tmp = TempDir::new(tag);
    let py_p = tmp.write(&format!("{rel_name}.py"), &emit_python(&res, true));
    let pyi_p = tmp.write(&format!("{rel_name}.pyi"), &emit_pyi(&res));
    ruff_check(&py_p);
    ruff_check(&pyi_p);
    (tmp, py_p, pyi_p)
}
