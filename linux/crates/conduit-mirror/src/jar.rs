//! One of our own helpers as a file on this computer, for adb to push.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use conduit_adb::{AdbError, Scid};

/// Removed when dropped.
pub(crate) struct LocalJar(PathBuf);

impl LocalJar {
    pub fn write(name: &str, id: Scid, bytes: &[u8]) -> Result<LocalJar, AdbError> {
        let path = std::env::temp_dir().join(format!("{name}-{}-{}.jar", std::process::id(), id.hex()));
        let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&path);
        let mut file = file.map_err(|e| AdbError::Spawn(e.kind().to_string()))?;
        let jar = LocalJar(path);
        file.write_all(bytes).map_err(|e| AdbError::Spawn(e.kind().to_string()))?;
        Ok(jar)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for LocalJar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
