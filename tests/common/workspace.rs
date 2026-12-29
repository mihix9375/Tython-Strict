//! RAII temporary directories and multi-file test projects using PID + atomic counter.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tython::analysis::checker::{check_source_with_loader, CheckResult};
use tython::analysis::module_loader::ModuleLoader;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(pub PathBuf);

impl TempDir
{
    pub fn new(tag: &str) -> Self
    {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tython_reg_{tag}_{}_{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path { &self.0 }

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

pub struct TestProject
{
    pub tmp: TempDir,
}

impl TestProject
{
    pub fn new(tag: &str) -> Self { Self { tmp: TempDir::new(tag) } }

    pub fn root(&self) -> &Path { &self.tmp.0 }

    pub fn file(&self, rel: &str, content: &str) -> PathBuf { self.tmp.write(rel, content) }

    pub fn check(&self, entry_rel: &str) -> CheckResult
    {
        let p = self.tmp.0.join(entry_rel);
        let src = fs::read_to_string(&p).unwrap();
        self.check_src(entry_rel, &src)
    }

    pub fn check_src(&self, entry_rel: &str, src: &str) -> CheckResult
    {
        let p = self.tmp.0.join(entry_rel);
        let mut loader = ModuleLoader::new(&[self.tmp.0.clone()]);
        check_source_with_loader(src, &p.to_string_lossy(), &mut loader)
    }
}
