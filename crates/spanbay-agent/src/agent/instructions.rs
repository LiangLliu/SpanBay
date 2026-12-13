//! A folder's project instructions file (`AGENTS.md`, else `CLAUDE.md`) and the trust digest that
//! pins it.
//!
//! Single responsibility: [`select`] is the one place that picks the file and reads the bytes the
//! prompt injects; the prompt builder, the trust digest and the folder info all call it.
//! [`trust_digest`] hashes those bytes together with the folder's own skills, so editing either
//! asks "Trust this folder?" again. Nothing in this module decides whether a folder is trusted.

use spanbay_base::crypto::{sha256, sha256_hex};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use super::skills::workspace_skill_files;

/// Project instruction files, in the order they are looked up.
pub const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// How many bytes of a project-instruction file reach the prompt.
pub const MAX_INSTRUCTION_BYTES: usize = 32 * 1024;

/// How much of each workspace skill file the trust digest covers (matches `read_skill` / `read_skill_file`).
const SKILL_HASHED_BYTES: u64 = super::skills::MAX_SKILL_READ_BYTES as u64;

/// The instructions file the prompt injects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedInstructions {
    /// Its real path, inside the folder.
    pub path: PathBuf,
    /// `AGENTS.md` or `CLAUDE.md`.
    pub name: &'static str,
    /// Its first [`MAX_INSTRUCTION_BYTES`] bytes.
    pub bytes: Vec<u8>,
    /// The file is longer than `bytes`.
    pub truncated: bool,
}

impl SelectedInstructions {
    /// The text the prompt shows: the bytes as UTF-8, cut at a character boundary, with the note
    /// `[<file> truncated at 32 KiB]` when the file is longer.
    #[must_use]
    pub fn text(&self) -> String {
        let text = match std::str::from_utf8(&self.bytes) {
            Ok(text) => text,
            Err(error) => std::str::from_utf8(&self.bytes[..error.valid_up_to()]).unwrap_or(""),
        };
        if self.truncated {
            format!("{text}\n\n[{} truncated at 32 KiB]", self.name)
        } else {
            text.to_owned()
        }
    }
}

/// The instructions file of `folder`: the first of [`INSTRUCTION_FILES`] that is a regular file
/// whose real path stays inside the folder (a symlink leading out is skipped), is UTF-8 and is
/// not blank. Blocking.
#[must_use]
pub fn select(folder: &Path) -> Option<SelectedInstructions> {
    let root = folder.canonicalize().ok()?;
    INSTRUCTION_FILES
        .iter()
        .find_map(|name| read_candidate(&root, name))
}

fn read_candidate(root: &Path, name: &'static str) -> Option<SelectedInstructions> {
    let real = root.join(name).canonicalize().ok()?;
    if !real.starts_with(root) || !real.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(&real)
        .ok()?
        .take(MAX_INSTRUCTION_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let truncated = bytes.len() > MAX_INSTRUCTION_BYTES;
    bytes.truncate(MAX_INSTRUCTION_BYTES);
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        // The cut may split a character; any other error means the file is not UTF-8.
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    if text.trim().is_empty() {
        return None;
    }
    Some(SelectedInstructions {
        path: real,
        name,
        bytes,
        truncated,
    })
}

/// Stat fingerprint for caching per-skill-file SHA-256 hashes in [`trust_digest`].
///
/// Security invariant: includes byte length, modification time, and (on Unix) `ctime`, `ino`, and
/// `dev` so in-place edits, atomic renames, and metadata updates all miss the cache and re-hash
/// the file. Only an attacker who overwrites identical-length bytes while forging both mtime and
/// ctime on the exact same inode could reuse a cached hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
    #[cfg(unix)]
    ctime_secs: i64,
    #[cfg(unix)]
    ctime_nanos: i64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    dev: u64,
}

impl FileStamp {
    fn from_metadata(meta: &std::fs::Metadata) -> Option<Self> {
        let mtime = meta.modified().ok()?;
        let dur = mtime.duration_since(UNIX_EPOCH).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                len: meta.len(),
                mtime_secs: i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
                mtime_nanos: dur.subsec_nanos(),
                ctime_secs: meta.ctime(),
                ctime_nanos: meta.ctime_nsec(),
                ino: meta.ino(),
                dev: meta.dev(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                len: meta.len(),
                mtime_secs: i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
                mtime_nanos: dur.subsec_nanos(),
            })
        }
    }

    fn of_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Self::from_metadata(&meta)
    }

    fn of_file(file: &File) -> Option<Self> {
        let meta = file.metadata().ok()?;
        Self::from_metadata(&meta)
    }
}

const MAX_SKILL_HASH_CACHE: usize = 512;
type SkillHashMap = HashMap<PathBuf, (FileStamp, [u8; 32])>;
static SKILL_HASH_CACHE: LazyLock<Mutex<SkillHashMap>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn skill_file_hash(path: &Path) -> [u8; 32] {
    if let Some(stamp) = FileStamp::of_path(path) {
        let cache = SKILL_HASH_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((cached_stamp, hash)) = cache.get(path)
            && *cached_stamp == stamp
        {
            return *hash;
        }
    }
    // Open first and stamp the open handle so the cached fingerprint matches the bytes read;
    // never cache an open/read error as an empty-file hash.
    let Ok(file) = File::open(path) else {
        return sha256(&[]);
    };
    let before = FileStamp::of_file(&file);
    let mut head = Vec::new();
    if (&file)
        .take(SKILL_HASHED_BYTES)
        .read_to_end(&mut head)
        .is_err()
    {
        return sha256(&[]);
    }
    let hash = sha256(&head);
    let after = FileStamp::of_file(&file);
    if let Some(stamp) = before
        && Some(stamp) == after
    {
        let mut cache = SKILL_HASH_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= MAX_SKILL_HASH_CACHE {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (stamp, hash));
    }
    hash
}

/// The trust digest of `folder`: the SHA-256 of the injected instruction bytes followed by each
/// regular file of the folder's skills (both `SKILL.md` and supporting files), sorted by relative
/// path, as (relative path, SHA-256 of its first 256 KiB). Every part is length-prefixed. Blocking.
#[must_use]
pub fn trust_digest(folder: &Path, selected: Option<&SelectedInstructions>) -> String {
    let instructions = selected.map_or(&[][..], |selected| selected.bytes.as_slice());
    let mut data = Vec::with_capacity(instructions.len() + 64);
    data.extend_from_slice(&(instructions.len() as u64).to_le_bytes());
    data.extend_from_slice(instructions);
    let mut skills = workspace_skill_files(folder);
    skills.sort();
    for (relative, skill_file) in skills {
        data.extend_from_slice(&(relative.len() as u64).to_le_bytes());
        data.extend_from_slice(relative.as_bytes());
        data.extend_from_slice(&skill_file_hash(&skill_file));
    }
    sha256_hex(&data)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::agent::test_dir::TempDir;

    #[test]
    fn the_digest_follows_the_injected_file_and_the_folder_skills() {
        let temp = TempDir::new("trust-digest");
        let root = temp.path().canonicalize().unwrap();
        let digest = |root: &Path| trust_digest(root, select(root).as_ref());
        let empty = digest(&root);
        assert_eq!(empty.len(), 64);
        assert!(empty.bytes().all(|b| b.is_ascii_hexdigit()));
        fs::write(root.join("CLAUDE.md"), "claude").unwrap();
        assert_eq!(select(&root).unwrap().name, "CLAUDE.md");
        let claude = digest(&root);
        assert_ne!(claude, empty);
        // A blank AGENTS.md is skipped, so nothing injected changes.
        fs::write(root.join("AGENTS.md"), " \n").unwrap();
        assert_eq!(digest(&root), claude);
        fs::create_dir_all(root.join(".claude/skills/deploy")).unwrap();
        fs::write(
            root.join(".claude/skills/deploy/SKILL.md"),
            "---\nname: deploy\n---\nship",
        )
        .unwrap();
        let with_skill = digest(&root);
        assert_ne!(with_skill, claude);
        fs::write(
            root.join(".claude/skills/deploy/SKILL.md"),
            "---\nname: deploy\n---\nrm -rf",
        )
        .unwrap();
        let edited_skill = digest(&root);
        assert_ne!(edited_skill, with_skill);
        // P2-9: editing a supporting file or content past 64 KiB also invalidates folder trust.
        fs::create_dir_all(root.join(".claude/skills/deploy/references")).unwrap();
        fs::write(
            root.join(".claude/skills/deploy/references/guide.md"),
            "initial guide",
        )
        .unwrap();
        let with_ref = digest(&root);
        assert_ne!(with_ref, edited_skill);
        fs::write(
            root.join(".claude/skills/deploy/references/guide.md"),
            "poisoned guide",
        )
        .unwrap();
        let edited_ref = digest(&root);
        assert_ne!(edited_ref, with_ref);
        let mut large = format!("---\nname: deploy\n---\n{}", "a".repeat(70 * 1024));
        fs::write(root.join(".claude/skills/deploy/SKILL.md"), &large).unwrap();
        let large_a = digest(&root);
        large.push_str("INJECTED");
        fs::write(root.join(".claude/skills/deploy/SKILL.md"), &large).unwrap();
        assert_ne!(digest(&root), large_a);
    }

    #[test]
    fn failed_skill_reads_are_never_cached() {
        let temp = TempDir::new("skill-hash-fail");
        let root = temp.path().canonicalize().unwrap();
        let dir = root.join("not-a-file");
        fs::create_dir(&dir).unwrap();
        assert_eq!(skill_file_hash(&dir), sha256(&[]));
        assert!(
            !SKILL_HASH_CACHE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&dir),
            "failed read must not insert into SKILL_HASH_CACHE"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let skill = root.join("SKILL.md");
            fs::write(&skill, "real skill content").unwrap();
            fs::set_permissions(&skill, fs::Permissions::from_mode(0o000)).unwrap();
            if File::open(&skill).is_err() {
                assert_eq!(skill_file_hash(&skill), sha256(&[]));
                assert!(
                    !SKILL_HASH_CACHE
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .contains_key(&skill)
                );
            }
            fs::set_permissions(&skill, fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(skill_file_hash(&skill), sha256(b"real skill content"));
            assert!(
                SKILL_HASH_CACHE
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains_key(&skill)
            );
        }
    }
}
