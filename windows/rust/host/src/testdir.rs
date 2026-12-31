//! A temporary folder for one test, removed afterwards.

use std::path::{Path, PathBuf};

pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let nanos = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("conduit-host-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
