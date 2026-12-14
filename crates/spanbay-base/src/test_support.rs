//! Fixtures other crates' tests share: [`SecretStore`] fakes and a canonical temporary directory.
//! Behind the `test-support` feature, never in a release build.
#![expect(
    clippy::expect_used,
    reason = "also built under `test-support` for other crates' tests: a failed fixture panics on purpose"
)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::error::AppError;
use crate::secrets::{MIN_REDACTION_CHARS, SecretHint, SecretStore, mask_secret_hint};

/// A unique temporary directory removed on drop, kept by its canonical path (macOS reaches the
/// temp root through a `/var` → `/private/var` link, and path checks compare canonical paths).
pub struct TempDir {
    _dir: tempfile::TempDir,
    pub path: PathBuf,
}

impl TempDir {
    #[must_use]
    pub fn new(label: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("spanbay-{label}-"))
            .tempdir()
            .expect("create temp dir");
        let path = fs::canonicalize(dir.path()).expect("canonical temp dir");
        Self { _dir: dir, path }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `content` to `relative`, creating parent folders.
    pub fn file(&self, relative: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path.join(relative);
        fs::create_dir_all(path.parent().expect("file has a parent")).expect("create parents");
        fs::write(&path, content).expect("write file");
        path
    }

    #[must_use]
    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path.join(relative)).expect("read file")
    }
}

/// An in-memory store that, like the SQLite store, enumerates its values at any length floor.
#[derive(Default)]
pub struct MemorySecretStore(Mutex<HashMap<String, String>>);

impl MemorySecretStore {
    /// Every stored `(ref, value)` pair.
    #[must_use]
    pub fn entries(&self) -> HashMap<String, String> {
        self.map().clone()
    }

    fn map(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn values_at_least(&self, min_chars: usize) -> Vec<String> {
        self.map()
            .values()
            .filter(|value| value.chars().count() >= min_chars)
            .cloned()
            .collect()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
        Ok(self.map().get(secret_ref).cloned())
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        self.map()
            .insert(secret_ref.to_owned(), plaintext.to_owned());
        self.hint(secret_ref)
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        Ok(self.map().remove(secret_ref).is_some())
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        let value = self.get(secret_ref)?;
        Ok(SecretHint {
            secret_ref: secret_ref.to_owned(),
            has_secret: value.is_some(),
            hint: value.as_deref().map(mask_secret_hint).unwrap_or_default(),
            updated_at_ms: 0,
        })
    }

    fn active_redaction_needles(&self) -> Vec<String> {
        self.values_at_least(MIN_REDACTION_CHARS)
    }

    fn try_redaction_needles_at_least(&self, min_chars: usize) -> Result<Vec<String>, AppError> {
        Ok(self.values_at_least(min_chars))
    }
}

fn offline() -> AppError {
    AppError::database("vault offline")
}

/// `inner` for reads and writes, but its redaction needles cannot be enumerated: the best-effort
/// list is empty and the `try_*` forms fail, so callers that persist text must withhold it.
pub struct NeedlesUnavailable<S>(pub S);

impl<S: SecretStore> SecretStore for NeedlesUnavailable<S> {
    fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
        self.0.get(secret_ref)
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        self.0.put(secret_ref, plaintext)
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        self.0.delete(secret_ref)
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        self.0.hint(secret_ref)
    }

    fn active_redaction_needles(&self) -> Vec<String> {
        Vec::new()
    }

    fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
        Err(offline())
    }

    fn try_redaction_needles_at_least(&self, _: usize) -> Result<Vec<String>, AppError> {
        Err(offline())
    }
}

/// An unreadable vault: every call fails with [`AppError::Database`] except the best-effort
/// needle list, which is empty.
pub struct UnreadableSecretStore;

impl SecretStore for UnreadableSecretStore {
    fn get(&self, _: &str) -> Result<Option<String>, AppError> {
        Err(offline())
    }

    fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
        Err(offline())
    }

    fn delete(&self, _: &str) -> Result<bool, AppError> {
        Err(offline())
    }

    fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
        Err(offline())
    }

    fn active_redaction_needles(&self) -> Vec<String> {
        Vec::new()
    }

    fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
        Err(offline())
    }

    fn try_redaction_needles_at_least(&self, _: usize) -> Result<Vec<String>, AppError> {
        Err(offline())
    }
}
