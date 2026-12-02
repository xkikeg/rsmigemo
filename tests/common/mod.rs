//! Helpers shared by the integration tests.

// Every test crate compiles its own copy and uses only some helpers.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// A fresh directory in the system temp directory, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    /// `name` keeps directories of different tests apart; the process ID
    /// keeps concurrent test runs apart.
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rsmigemo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Write `contents` to the file `name` in the directory.
    pub fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
