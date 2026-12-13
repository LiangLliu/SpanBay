//! The one temporary-directory helper of the agent tests.

use std::fs;
use std::path::{Path, PathBuf};

/// A unique temporary directory removed on drop, kept by its canonical path (macOS reaches the
/// temp root through a `/var` → `/private/var` link, and the path checks compare canonical paths).
pub(crate) struct TempDir {
    _dir: tempfile::TempDir,
    pub(crate) path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("spanbay-{label}-"))
            .tempdir()
            .unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        Self { _dir: dir, path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `content` to `relative`, creating parent folders.
    pub(crate) fn file(&self, relative: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    pub(crate) fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path.join(relative)).unwrap()
    }
}
