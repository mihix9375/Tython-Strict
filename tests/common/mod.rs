//! Shared helpers for the 63-issue regression test suites.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tython::analysis::checker::{check_source, CheckResult};
use tython::codegen::{emit_pyi, emit_python};

pub struct TempDir(pub PathBuf);

impl TempDir
{
    pub fn new(tag: &str) -> Self
    {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tython_reg_{tag}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn write(&self, rel: &str, content: &str) -> PathBuf
    {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for TempDir
{
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

pub fn codes(src: &str) -> Vec<String>
{
    check_source(src, "repro.typy").diagnostics.into_iter().map(|d| d.code).collect()
}

pub fn find_python() -> (String, Vec<&'static str>)
{
    if let Ok(p) = std::env::var("TYTHON_PYTHON") { if !p.is_empty() { return (p, vec![]); } }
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
}

pub fn ruff_check(file: &Path)
{
    let venv_ruff = if cfg!(windows) { Path::new(".venv/Scripts/ruff.exe") } else { Path::new(".venv/bin/ruff") };
    let bin = if venv_ruff.is_file() { venv_ruff.to_path_buf() }
    else if Command::new("ruff").arg("--version").output().is_ok_and(|o| o.status.success()) { PathBuf::from("ruff") }
    else { return; };
    let out = Command::new(bin).arg("check").arg(file).output().expect("run ruff");
    assert!(out.status.success(), "ruff failed for {}:\n{}{}", file.display(), String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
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

pub fn abs_python() -> PathBuf
{
    let (p, _) = find_python();
    fs::canonicalize(&p).unwrap_or_else(|_| PathBuf::from(p))
}
