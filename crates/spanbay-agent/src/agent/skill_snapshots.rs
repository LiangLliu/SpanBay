//! Content-addressed copies of the skill texts users attach to messages.
//!
//! The layout `<data dir>/skill-snapshots/<sha256>`, writing a text once
//! under its hash, reading it back only when the name is a well-formed hash and the bytes still
//! hash to it, and removing the copies no message references. A message keeps reading the text
//! it was sent with, so the prompt prefix the provider caches stays the same when the skill's
//! file changes. The hash comes from stored message metadata, which is untrusted input: a name
//! that is not 64 lower-case hex digits never becomes a path. The files are plain, not encrypted.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use spanbay_base::crypto::sha256_hex;
use spanbay_base::platform::{create_private_dir_all, write_atomic};

use super::skills::SKILL_INLINE_MAX_BYTES;

/// The snapshot folder's name below the data folder.
pub const SNAPSHOT_DIR: &str = "skill-snapshots";

/// Most bytes a snapshot may hold: one inlined skill text plus its truncation note.
const MAX_SNAPSHOT_BYTES: u64 = SKILL_INLINE_MAX_BYTES as u64 + 256;

/// Whether `sha256` is 64 lower-case hex digits.
#[must_use]
pub fn is_sha256_hex(sha256: &str) -> bool {
    sha256.len() == 64
        && sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The file of snapshot `sha256` below `root`, or `None` for a malformed hash.
fn snapshot_path(root: &Path, sha256: &str) -> Option<PathBuf> {
    is_sha256_hex(sha256).then(|| root.join(sha256))
}

/// Stores `text` under its SHA-256 below `root` and returns the hash; a snapshot already there
/// is kept as it is (the same name means the same bytes).
///
/// # Errors
/// A text over the snapshot size, or a failed write.
pub fn write_snapshot(root: &Path, text: &str) -> io::Result<String> {
    if text.len() as u64 > MAX_SNAPSHOT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "skill text is over the snapshot size",
        ));
    }
    let sha256 = sha256_hex(text.as_bytes());
    let path = root.join(&sha256);
    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return Ok(sha256);
    }
    create_private_dir_all(root)?;
    write_atomic(&path, text.as_bytes(), true)?;
    Ok(sha256)
}

/// The text of snapshot `sha256` below `root`; `None` when the hash is malformed, the file is
/// missing, not a regular file, too large, not UTF-8 or no longer hashes to `sha256`.
#[must_use]
pub fn read_snapshot(root: &Path, sha256: &str) -> Option<String> {
    let path = snapshot_path(root, sha256)?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SNAPSHOT_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .ok()?
        .take(MAX_SNAPSHOT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_SNAPSHOT_BYTES || sha256_hex(&bytes) != sha256 {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Removes every entry below `root` whose name is not in `keep` (symlinks are removed, never
/// followed) and returns how many went. A missing folder is zero.
pub fn gc(root: &Path, keep: &HashSet<String>) -> usize {
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|name| keep.contains(name)) {
            continue;
        }
        let path = entry.path();
        let gone = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        if gone.is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_reads_back_only_under_a_well_formed_matching_hash() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(SNAPSHOT_DIR);
        let sha = write_snapshot(&root, "skill text").unwrap();
        assert!(is_sha256_hex(&sha));
        assert_eq!(read_snapshot(&root, &sha).as_deref(), Some("skill text"));
        // Writing the same text again keeps the file.
        assert_eq!(write_snapshot(&root, "skill text").unwrap(), sha);

        // Malformed hashes never become paths, so nothing outside the folder is read.
        fs::write(temp.path().join("outside"), "secret").unwrap();
        for bad in [
            "../outside",
            "/etc/passwd",
            "",
            &sha.to_uppercase(),
            &sha[..63],
        ] {
            assert_eq!(read_snapshot(&root, bad), None, "{bad}");
        }
        // Changed bytes no longer match their name.
        fs::write(root.join(&sha), "tampered").unwrap();
        assert_eq!(read_snapshot(&root, &sha), None);
        // Too large to be a snapshot.
        let big = "x".repeat(MAX_SNAPSHOT_BYTES as usize + 1);
        assert_eq!(
            write_snapshot(&root, &big).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_snapshot_is_not_followed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(SNAPSHOT_DIR);
        fs::create_dir_all(&root).unwrap();
        let target = temp.path().join("target");
        fs::write(&target, "text").unwrap();
        let sha = sha256_hex(b"text");
        std::os::unix::fs::symlink(&target, root.join(&sha)).unwrap();
        assert_eq!(read_snapshot(&root, &sha), None);
        assert_eq!(gc(&root, &HashSet::new()), 1);
        assert!(target.exists());
    }

    #[test]
    fn gc_keeps_only_referenced_snapshots() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(SNAPSHOT_DIR);
        let kept = write_snapshot(&root, "kept").unwrap();
        let dropped = write_snapshot(&root, "dropped").unwrap();
        let keep = HashSet::from([kept.clone()]);
        assert_eq!(gc(&root, &keep), 1);
        assert!(read_snapshot(&root, &kept).is_some());
        assert!(read_snapshot(&root, &dropped).is_none());
        assert_eq!(gc(&temp.path().join("missing"), &keep), 0);
    }
}
