//! The file-database fixture of the connection-layer tests.

use std::path::PathBuf;

/// A database path in a private directory, removed with its `-wal`, `-shm` and `.secrets`
/// siblings on drop.
pub(super) struct TestDb {
    _dir: tempfile::TempDir,
    pub(super) path: PathBuf,
}

impl TestDb {
    pub(super) fn new(name: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("spanbay-storage-{name}-"))
            .tempdir()
            .unwrap();
        let path = dir.path().join("workspace.sqlite");
        Self { _dir: dir, path }
    }
}
