//! Files the user chose in a save dialog and the core wrote.
//!
//! Single responsibility: remember the newest saved files so `reveal_path` (in `spanbay-app`)
//! may show them ("Show in Finder" on the export toast); the oldest are forgotten first.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::AppStateInner;

/// Files the user saved that may be revealed; the oldest are forgotten first.
pub const USER_FILES_KEPT: usize = 64;

/// The files the user chose in a save dialog and the core wrote, newest last.
#[derive(Debug, Default)]
pub(crate) struct UserFiles(Mutex<VecDeque<PathBuf>>);

impl UserFiles {
    fn note(&self, path: PathBuf) {
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        files.retain(|known| known != &path);
        if files.len() == USER_FILES_KEPT {
            files.pop_front();
        }
        files.push_back(path);
    }

    fn snapshot(&self) -> Vec<PathBuf> {
        let files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        files.iter().cloned().collect()
    }
}

impl AppStateInner {
    /// Remembers a file the user chose in a save dialog and the core just wrote, so
    /// `reveal_path` may show it ("Show in Finder" on the export toast).
    pub fn note_user_file(&self, path: &Path) {
        self.user_files
            .note(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
    }

    /// The files noted by [`Self::note_user_file`], oldest first.
    #[must_use]
    pub fn user_files(&self) -> Vec<PathBuf> {
        self.user_files.snapshot()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_file_list_forgets_the_oldest() {
        let files = UserFiles::default();
        for index in 0..=USER_FILES_KEPT {
            files.note(PathBuf::from(format!("/f/{index}")));
        }
        let kept = files.snapshot();
        assert_eq!(kept.len(), USER_FILES_KEPT);
        assert_eq!(kept[0], PathBuf::from("/f/1"));
        files.note(PathBuf::from("/f/1"));
        assert_eq!(files.snapshot().last(), Some(&PathBuf::from("/f/1")));
        assert_eq!(files.snapshot().len(), USER_FILES_KEPT);
    }
}
