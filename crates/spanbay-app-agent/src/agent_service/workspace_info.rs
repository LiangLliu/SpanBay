//! What the composer asks about a chat's folder: its git branch, project instructions and skill
//! folders, and a fuzzy file search for `@` mentions.
//!
//! Single responsibility: cheap, read-only looks at a folder. Nothing runs a process: the branch
//! comes from `.git/HEAD`. Everything here blocks on the disk, so a shell calls it from the
//! blocking pool.

use std::cmp::Ordering as CmpOrdering;
use std::collections::BinaryHeap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use spanbay_agent::agent::git_head::read_head;
use spanbay_agent::agent::instructions::select;
use spanbay_agent::agent::skills::discover_skills;
use spanbay_agent::agent::tools::fs::{
    PathGuard, approval_reason, canonical_workspace, check_workspace,
};
use spanbay_app::app::AppState;
use spanbay_base::error::AppError;
use spanbay_store::{agent, workspace};

/// Skill folders of a workspace, relative to it (the folders `agent::skills` scans).
const WORKSPACE_SKILL_DIRS: [&str; 2] = [".claude/skills", ".agents/skills"];

/// Directories no walk descends into (the file tools' skip list, matched ASCII case-insensitively).
const SKIPPED_DIRS: [&str; 3] = [".git", "node_modules", "target"];

/// Whether `name` is one of [`SKIPPED_DIRS`] (ASCII case-insensitive for macOS APFS/HFS+).
fn is_skipped_dir(name: &OsStr) -> bool {
    SKIPPED_DIRS
        .iter()
        .any(|skip| name.eq_ignore_ascii_case(skip))
}

/// Directory entries one search looks at before it gives up on a huge tree.
const MAX_VISITED: usize = 50_000;

/// Deepest directory nesting a search follows.
const MAX_DEPTH: usize = 24;
/// Results returned when the caller gives no limit.
const DEFAULT_LIMIT: u32 = 50;

/// Most results one search returns.
const MAX_LIMIT: u32 = 200;

/// Longest query accepted, in characters.
const MAX_QUERY_CHARS: usize = 200;

/// A folder of skills inside the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSkillDir {
    /// The folder relative to the workspace (`.claude/skills`).
    pub dir: String,
    /// Skills found in it.
    pub skills: u32,
}

/// Whether a workspace search hit is a regular file or a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceEntryKind {
    File,
    Dir,
}

/// One file or directory hit from [`workspace_search_files_impl`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchEntry {
    /// Workspace-relative path with `/` separators (no leading or trailing `/`).
    pub path: String,
    /// Whether `path` is a file or a directory.
    pub kind: WorkspaceEntryKind,
    /// Byte size for regular files (from walk metadata without following symlinks); `None` for dirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// What `agent_workspace_info` reports about a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    /// The folder as given.
    pub path: String,
    /// The folder exists and is a directory.
    pub exists: bool,
    /// The checked-out branch, or the short commit id of a detached HEAD; `None` outside a git
    /// repository, for an untrusted folder, or when `HEAD` fails the trust checks.
    pub git_branch: Option<String>,
    /// HEAD is a commit, not a branch.
    pub git_detached: bool,
    /// `AGENTS.md`, else `CLAUDE.md`, when the folder has one.
    pub instructions_file: Option<String>,
    /// The workspace skill folders that exist, with their skill counts.
    pub skill_dirs: Vec<WorkspaceSkillDir>,
    /// The user trusted this folder ("Trust this folder?"): only then are the instructions and
    /// the folder skills loaded into the chat; untrusted, they are listed here but not injected
    pub trusted: bool,
    /// The folder is trusted but its instructions file or its skills changed since
    /// ("Instructions changed"): neither is loaded until the user trusts the folder again.
    pub instructions_changed: bool,
}

fn require_absolute(path: &str) -> Result<&Path, AppError> {
    let folder = Path::new(path);
    if folder.is_absolute() {
        Ok(folder)
    } else {
        Err(AppError::validation("the folder path must be absolute"))
    }
}

/// The skill folders of the canonical workspace `root` that stay inside it.
fn skill_dirs(root: &Path) -> Vec<WorkspaceSkillDir> {
    WORKSPACE_SKILL_DIRS
        .iter()
        .filter_map(|dir| {
            let real = fs::canonicalize(root.join(dir)).ok()?;
            if !real.starts_with(root) || !real.is_dir() {
                return None;
            }
            let label = (*dir).to_owned();
            let found = discover_skills(&[real], std::slice::from_ref(&label));
            Some(WorkspaceSkillDir {
                dir: label,
                skills: u32::try_from(found.len()).unwrap_or(u32::MAX),
            })
        })
        .collect()
}

/// The folder's git branch, project instructions file and skill folders.
///
/// A folder that does not exist is a valid answer (`exists: false`): the chip shows "Folder
/// missing".
///
/// # Errors
/// [`AppError::Validation`] when `path` is not absolute.
pub fn agent_workspace_info_impl(state: &AppState, path: &str) -> Result<WorkspaceInfo, AppError> {
    let folder = require_absolute(path)?;
    let mut info = WorkspaceInfo {
        path: path.to_owned(),
        exists: false,
        git_branch: None,
        git_detached: false,
        instructions_file: None,
        skill_dirs: Vec::new(),
        trusted: false,
        instructions_changed: false,
    };
    let Ok(root) = fs::canonicalize(folder) else {
        return Ok(info);
    };
    if !root.is_dir() {
        return Ok(info);
    }
    info.exists = true;
    info.skill_dirs = skill_dirs(&root);
    let key = spanbay_base::platform::normalize_display_path(&root);
    info.trusted = agent::is_folder_trusted(&*state.db().conn()?, &key)?;
    if info.trusted {
        let trust = super::trust::folder_trust(state, &root);
        info.instructions_changed = !trust.pinned;
        info.instructions_file = trust.instructions.map(|selected| selected.name.to_owned());
    } else {
        info.instructions_file = select(&root).map(|selected| selected.name.to_owned());
    }
    // The branch of an untrusted folder is not shown (the prompt leaves it out too).
    if info.trusted
        && let Some(head) = read_head(&root)
    {
        info.git_branch = Some(head.name);
        info.git_detached = head.detached;
    }
    Ok(info)
}

/// Rank of a match (lower is better): exact file name, substring of the file name, substring of
/// the path, subsequence of the name, subsequence of the path; `None` when it is not even a
/// subsequence.
fn match_rank(path: &str, query: &str) -> Option<u8> {
    let path = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    if name == query {
        return Some(0);
    }
    if name.contains(query) {
        return Some(1);
    }
    if path.contains(query) {
        return Some(2);
    }
    if is_subsequence(query, name) {
        return Some(3);
    }
    is_subsequence(query, &path).then_some(4)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut rest = haystack.chars();
    needle.chars().all(|c| rest.any(|h| h == c))
}

/// Resolves a relative directory `prefix` below `root` without following any symlink, rejecting
/// `..`, skipped directories, and `PathGuard`-denied locations. Returns `None` when the folder
/// does not exist or cannot be drilled into.
fn resolve_drill_dir(root: &Path, guard: &PathGuard, prefix: &str) -> Option<(PathBuf, usize)> {
    if prefix.is_empty() {
        return Some((root.to_path_buf(), 0));
    }
    let mut current = root.to_path_buf();
    let mut depth = 0usize;
    for component in Path::new(prefix).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => {
                if is_skipped_dir(name) {
                    return None;
                }
                current.push(name);
                let meta = fs::symlink_metadata(&current).ok()?;
                if meta.file_type().is_symlink()
                    || !meta.is_dir()
                    || guard.denies(&current)
                    || approval_reason(root, &current, false).is_some()
                {
                    return None;
                }
                depth += 1;
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let canonical = fs::canonicalize(&current).ok()?;
    if !canonical.starts_with(root)
        || !canonical.is_dir()
        || guard.denies(&canonical)
        || approval_reason(root, &canonical, false).is_some()
        || is_dir_ignored(root, &canonical)
    {
        return None;
    }
    Some((canonical, depth))
}

/// Shared [`ignore::WalkBuilder`] configuration for workspace file search, folder listings, and
/// [`is_dir_ignored`], so every surface honours the same ignore sources (`.gitignore`, `.ignore`,
/// `.git/info/exclude`, and ancestor ignore files above the bound root).
pub(super) fn workspace_walk_builder(path: &Path) -> ignore::WalkBuilder {
    let mut builder = ignore::WalkBuilder::new(path);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .require_git(false)
        .follow_links(false);
    builder
}

/// Whether `dir` (or any directory component between `root` and `dir`) is ignored by `.gitignore`,
/// `.ignore`, or `.git/info/exclude` — including ancestor ignore files above `root` — using the
/// exact same [`ignore::WalkBuilder`] matching rules as [`run_walk`].
pub(super) fn is_dir_ignored(root: &Path, dir: &Path) -> bool {
    let Ok(relative) = dir.strip_prefix(root) else {
        return false;
    };
    if relative.as_os_str().is_empty() {
        return false;
    }
    let mut matchers = workspace_walk_builder(root).build_matchers();
    matchers
        .first_mut()
        .is_some_and(|matcher| matcher.matched(relative, true).is_ignore())
}

/// Parsed search mode for `workspace_search_files_impl`.
enum SearchPlan {
    /// Direct children of `dir` (empty rest after trailing `/`), sorted directories first.
    DirectChildren { dir: PathBuf },
    /// Recursive fuzzy search below `walk_root` matching `query` against paths relative to
    /// `walk_root`, capped at `max_depth`.
    Fuzzy {
        walk_root: PathBuf,
        max_depth: usize,
        query: String,
    },
    /// A trailing-`/` drill-in target that does not exist or is disallowed.
    Empty,
}

fn plan_search(root: &Path, guard: &PathGuard, raw_query: &str) -> SearchPlan {
    let normalized = raw_query.trim().replace('\\', "/");
    if normalized.is_empty() {
        return SearchPlan::Fuzzy {
            walk_root: root.to_path_buf(),
            max_depth: MAX_DEPTH + 1,
            query: String::new(),
        };
    }
    let explicit_dir = normalized.ends_with('/');
    let mut trimmed = normalized.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed = trimmed.trim_start_matches('/');
    if explicit_dir {
        let prefix = trimmed.trim_end_matches('/');
        return match resolve_drill_dir(root, guard, prefix) {
            Some((dir, _)) => SearchPlan::DirectChildren { dir },
            None => SearchPlan::Empty,
        };
    }
    if let Some((prefix, rest)) = trimmed.rsplit_once('/') {
        let prefix = prefix.trim_end_matches('/');
        if !prefix.is_empty()
            && let Some((dir, depth)) = resolve_drill_dir(root, guard, prefix)
        {
            return SearchPlan::Fuzzy {
                walk_root: dir,
                max_depth: (MAX_DEPTH + 1).saturating_sub(depth).max(1),
                query: rest.to_lowercase(),
            };
        }
    }
    SearchPlan::Fuzzy {
        walk_root: root.to_path_buf(),
        max_depth: MAX_DEPTH + 1,
        query: trimmed.to_lowercase(),
    }
}

/// Lightweight walk candidate ranked BEFORE calling `symlink_metadata` so only the returned page
/// pays for `lstat` syscalls.
#[derive(Debug, Eq)]
struct Candidate {
    rank: u8,
    direct_children: bool,
    path: String,
    full_path: PathBuf,
    kind: WorkspaceEntryKind,
}

impl Candidate {
    fn key(&self) -> (u8, usize, bool, &str) {
        (
            self.rank,
            if self.direct_children {
                0
            } else {
                self.path.len()
            },
            self.kind != WorkspaceEntryKind::Dir,
            self.path.as_str(),
        )
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

/// `path` below `root` with `/` separators.
fn relative_slashed(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<_> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    parts.join("/")
}

/// Walks `walk_root` with `ignore::WalkBuilder`, respecting `.gitignore`/`.ignore` (also outside
/// git repositories), skipping symlinks, case-insensitive `SKIPPED_DIRS`, `PathGuard`-denied
/// locations, and sensitive files/dirs (`approval_reason`). Keeps only the top `limit` ranked
/// candidates in a bounded max-heap and stats ONLY the returned page afterwards.
fn run_walk(
    root: &Path,
    walk_root: &Path,
    guard: &PathGuard,
    max_depth: usize,
    direct_children: bool,
    query: &str,
    limit: usize,
) -> Vec<WorkspaceSearchEntry> {
    let visited = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&visited);
    let filter_guard = guard.clone();
    let filter_root = root.to_path_buf();
    let mut builder = workspace_walk_builder(walk_root);
    let walker = builder
        .max_depth(Some(max_depth))
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            if seen.fetch_add(1, Ordering::Relaxed) >= MAX_VISITED {
                return true;
            }
            let Some(ft) = entry.file_type() else {
                return false;
            };
            if ft.is_symlink() || filter_guard.denies(entry.path()) {
                return false;
            }
            if ft.is_dir() && is_skipped_dir(entry.file_name()) {
                return false;
            }
            if approval_reason(&filter_root, entry.path(), false).is_some() {
                return false;
            }
            true
        })
        .build();

    let prefix_strip = (walk_root != root).then(|| {
        let mut prefix = relative_slashed(root, walk_root);
        prefix.push('/');
        prefix
    });
    let mut top: BinaryHeap<Candidate> = BinaryHeap::with_capacity(limit + 1);
    for result in walker {
        let Ok(entry) = result else { continue };
        if entry.depth() == 0 {
            continue;
        }
        if visited.load(Ordering::Relaxed) > MAX_VISITED {
            break;
        }
        let Some(ft) = entry.file_type() else {
            continue;
        };
        let kind = if ft.is_dir() {
            WorkspaceEntryKind::Dir
        } else if ft.is_file() {
            WorkspaceEntryKind::File
        } else {
            continue;
        };
        let relative = relative_slashed(root, entry.path());
        let rank = if direct_children || query.is_empty() {
            0
        } else {
            let subject = prefix_strip
                .as_deref()
                .and_then(|prefix| relative.strip_prefix(prefix))
                .unwrap_or(&relative);
            let Some(rank) = match_rank(subject, query) else {
                continue;
            };
            rank
        };
        let candidate = Candidate {
            rank,
            direct_children,
            path: relative,
            full_path: entry.into_path(),
            kind,
        };
        if top.len() < limit {
            top.push(candidate);
        } else if let Some(worst) = top.peek()
            && candidate < *worst
        {
            top.pop();
            top.push(candidate);
        }
    }
    // Stat ONLY the returned page (up to `limit` entries) after ranking completes.
    top.into_sorted_vec()
        .into_iter()
        .map(|cand| {
            let size = (cand.kind == WorkspaceEntryKind::File)
                .then(|| {
                    fs::symlink_metadata(&cand.full_path)
                        .ok()
                        .filter(|meta| meta.file_type().is_file())
                        .map(|meta| meta.len())
                })
                .flatten();
            WorkspaceSearchEntry {
                path: cand.path,
                kind: cand.kind,
                size,
            }
        })
        .collect()
}

/// Files and folders below `path` matching `query` for `@` mentions, at most `limit` (default 50,
/// cap 200).
///
/// `path` must pass [`check_workspace`] and match a folder bound to a chat session (never `/` or
/// `$HOME`). Respects `.gitignore` and `.ignore` (including outside git repositories), never
/// follows symlinks, and skips `.git`, `node_modules`, `target` (case-insensitively), sensitive
/// files/dirs (`approval_reason`), and [`PathGuard`]-denied locations. A query ending with `/`
/// drills into that directory and lists its direct children sorted directories-first; a prefix
/// like `src/ma` searches under `src/`. Otherwise fuzzy-matches across the workspace (exact name,
/// name substring, path substring, subsequence; shorter paths first) under the visit cap and stats
/// only the returned page.
///
/// # Errors
/// [`AppError::Validation`] for a relative, missing, unbound, disallowed or denied folder, or a
/// query over 200 chars.
pub fn workspace_search_files_impl(
    state: &AppState,
    path: &str,
    query: &str,
    limit: Option<u32>,
) -> Result<Vec<WorkspaceSearchEntry>, AppError> {
    let folder = require_absolute(path)?;
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::validation(format!(
            "the search text is longer than {MAX_QUERY_CHARS} characters"
        )));
    }
    let root = canonical_workspace(folder)?;
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    check_workspace(&root, home.as_deref(), None)?;
    let guard = PathGuard::for_process(state.data_dirs().map(|dirs| dirs.root.as_path()));
    if guard.denies(&root) {
        return Err(AppError::validation(format!(
            "{path} is a protected location and cannot be searched"
        )));
    }
    let key = spanbay_base::platform::normalize_display_path(&root);
    let bound_folders = workspace::agent_session_folders(&*state.db().conn()?)?;
    let is_bound = bound_folders.iter().any(|dir| {
        dir == &key
            || fs::canonicalize(dir)
                .ok()
                .is_some_and(|canon| canon == root)
    });
    if !is_bound {
        return Err(AppError::validation(
            "only a folder bound to a chat session can be searched",
        ));
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let entries = match plan_search(&root, &guard, query) {
        SearchPlan::Empty => return Ok(Vec::new()),
        SearchPlan::DirectChildren { dir } => run_walk(&root, &dir, &guard, 1, true, "", limit),
        SearchPlan::Fuzzy {
            walk_root,
            max_depth,
            query,
        } => run_walk(&root, &walk_root, &guard, max_depth, false, &query, limit),
    };
    Ok(entries)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(label: &str) -> Self {
            let path = fs::canonicalize(std::env::temp_dir())
                .unwrap()
                .join(format!("spanbay-wsinfo-{label}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, relative: &str, text: &str) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A fresh state that trusts `path` (only a trusted folder reports its branch).
    fn trusting(path: &str) -> AppState {
        let state = AppState::open_in_memory().unwrap();
        crate::agent_service::agent_folder_trust_set_impl(&state, path, true).unwrap();
        state
    }

    #[test]
    fn saf3_only_a_trusted_folder_reports_its_branch() {
        let folder = Folder::new("saf3");
        folder.file(".git/HEAD", "ref: refs/heads/main\n");
        let state = AppState::open_in_memory().unwrap();
        let info = agent_workspace_info_impl(&state, folder.path()).unwrap();
        assert!(!info.trusted && info.git_branch.is_none());
        let info = agent_workspace_info_impl(&trusting(folder.path()), folder.path()).unwrap();
        assert_eq!(info.git_branch.as_deref(), Some("main"));
    }

    #[test]
    fn info_reads_branch_instructions_and_skill_folders() {
        let folder = Folder::new("info");
        folder.file(".git/HEAD", "ref: refs/heads/feature/chat\n");
        folder.file("CLAUDE.md", "rules");
        folder.file(
            ".agents/skills/alpha/SKILL.md",
            "---\nname: alpha\n---\nbody",
        );
        let info = agent_workspace_info_impl(&trusting(folder.path()), folder.path()).unwrap();
        assert!(info.exists);
        assert_eq!(info.git_branch.as_deref(), Some("feature/chat"));
        assert!(!info.git_detached);
        assert_eq!(info.instructions_file.as_deref(), Some("CLAUDE.md"));
        assert_eq!(
            info.skill_dirs,
            [WorkspaceSkillDir {
                dir: ".agents/skills".into(),
                skills: 1
            }]
        );

        folder.file("AGENTS.md", "more rules");
        folder.file(".git/HEAD", "0123456789abcdef0123456789abcdef01234567\n");
        let info = agent_workspace_info_impl(&trusting(folder.path()), folder.path()).unwrap();
        assert_eq!(info.instructions_file.as_deref(), Some("AGENTS.md"));
        assert_eq!(info.git_branch.as_deref(), Some("0123456"));
        assert!(info.git_detached);
    }

    #[test]
    fn info_follows_a_worktree_pointer_and_an_ancestor_repository() {
        let folder = Folder::new("worktree");
        folder.file("real/HEAD", "ref: refs/heads/wt\n");
        folder.file("tree/.git", "gitdir: ../real\n");
        let tree = folder.0.join("tree");
        let info =
            agent_workspace_info_impl(&trusting(tree.to_str().unwrap()), tree.to_str().unwrap())
                .unwrap();
        assert_eq!(info.git_branch.as_deref(), Some("wt"));

        folder.file(".git/HEAD", "ref: refs/heads/main\n");
        folder.file("pkg/src/lib.rs", "");
        let src = folder.0.join("pkg/src");
        let info =
            agent_workspace_info_impl(&trusting(src.to_str().unwrap()), src.to_str().unwrap())
                .unwrap();
        assert_eq!(info.git_branch.as_deref(), Some("main"));
    }

    #[test]
    fn info_of_a_missing_folder_says_so_and_a_relative_path_is_refused() {
        let folder = Folder::new("missing");
        let missing = folder.0.join("gone");
        let info = agent_workspace_info_impl(
            &AppState::open_in_memory().unwrap(),
            missing.to_str().unwrap(),
        )
        .unwrap();
        assert!(!info.exists);
        assert!(info.git_branch.is_none() && info.skill_dirs.is_empty());
        assert!(matches!(
            agent_workspace_info_impl(&AppState::open_in_memory().unwrap(), "relative/dir"),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn a_skill_folder_that_leaves_the_workspace_is_not_reported() {
        let outside = Folder::new("outside");
        outside.file("skills/x/SKILL.md", "---\nname: x\n---\n");
        let folder = Folder::new("link");
        fs::create_dir_all(folder.0.join(".claude")).unwrap();
        symlink(outside.0.join("skills"), folder.0.join(".claude/skills")).unwrap();
        assert!(
            agent_workspace_info_impl(&AppState::open_in_memory().unwrap(), folder.path())
                .unwrap()
                .skill_dirs
                .is_empty()
        );
    }

    fn bound_state(folder: &Folder) -> AppState {
        let state = AppState::open_in_memory().unwrap();
        crate::agent_service::agent_session_create_impl(
            &state,
            spanbay_agent::agent::model::AgentSessionInput {
                workspace_dir: Some(folder.path().to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        state
    }

    fn search(folder: &Folder, query: &str, limit: Option<u32>) -> Vec<WorkspaceSearchEntry> {
        let state = bound_state(folder);
        workspace_search_files_impl(&state, folder.path(), query, limit).unwrap()
    }

    fn search_paths(folder: &Folder, query: &str, limit: Option<u32>) -> Vec<String> {
        search(folder, query, limit)
            .into_iter()
            .map(|entry| entry.path)
            .collect()
    }

    #[test]
    fn search_ranks_name_hits_first_returns_dirs_and_skips_bulky_and_linked_folders() {
        let folder = Folder::new("search");
        folder.file("src/app/main.rs", "");
        folder.file("src/app/domain/model.rs", "");
        folder.file("docs/main-notes.md", "");
        folder.file("node_modules/main.js", "");
        folder.file("target/debug/main", "");
        folder.file(".git/main", "");
        let outside = Folder::new("search-out");
        outside.file("main.rs", "");
        symlink(&outside.0, folder.0.join("linked")).unwrap();

        // Name substring hits first (shorter path first, including matching dir `src/app/domain`),
        // then a path-only substring hit.
        assert_eq!(
            search(&folder, "MAIN", None),
            [
                WorkspaceSearchEntry {
                    path: "src/app/domain".into(),
                    kind: WorkspaceEntryKind::Dir,
                    size: None,
                },
                WorkspaceSearchEntry {
                    path: "src/app/main.rs".into(),
                    kind: WorkspaceEntryKind::File,
                    size: Some(0),
                },
                WorkspaceSearchEntry {
                    path: "docs/main-notes.md".into(),
                    kind: WorkspaceEntryKind::File,
                    size: Some(0),
                },
                WorkspaceSearchEntry {
                    path: "src/app/domain/model.rs".into(),
                    kind: WorkspaceEntryKind::File,
                    size: Some(0),
                },
            ]
        );
        assert_eq!(
            search_paths(&folder, "adm", None),
            ["src/app/domain", "src/app/domain/model.rs"],
            "subsequence over the whole path"
        );
        assert!(search(&folder, "zzz", None).is_empty());
    }

    #[test]
    fn search_respects_gitignore_and_ignore_outside_git_repos() {
        let folder = Folder::new("gitignore");
        folder.file(".gitignore", "dist/\n*.log\n");
        folder.file(".ignore", "scratch.txt\n");
        folder.file("src/lib.rs", "");
        folder.file("dist/bundle.js", "");
        folder.file("debug.log", "");
        folder.file("scratch.txt", "");

        let paths = search_paths(&folder, "", None);
        assert!(paths.contains(&"src".to_owned()));
        assert!(paths.contains(&"src/lib.rs".to_owned()));
        assert!(!paths.iter().any(|path| path.contains("dist")));
        assert!(!paths.iter().any(|path| path.ends_with(".log")));
        assert!(!paths.iter().any(|path| path == "scratch.txt"));
        // Drilling directly into an ignored directory does not leak its ignored files.
        assert!(search(&folder, "dist/", None).is_empty());
    }

    #[test]
    fn search_drills_into_directories_dirs_first_and_rejects_escapes() {
        let folder = Folder::new("drill");
        folder.file("src/z_file.rs", "hello");
        folder.file("src/a_file.rs", "ab");
        folder.file("src/sub_b/deep.rs", "");
        folder.file("src/sub_a/nested/file.rs", "");
        folder.file("other/main.rs", "");
        let outside = Folder::new("drill-out");
        outside.file("secret.txt", "");
        symlink(&outside.0, folder.0.join("src/link_dir")).unwrap();

        // Empty rest after trailing `/` lists direct children only, dirs first, skipping symlinks.
        assert_eq!(
            search(&folder, "src/", None),
            [
                WorkspaceSearchEntry {
                    path: "src/sub_a".into(),
                    kind: WorkspaceEntryKind::Dir,
                    size: None,
                },
                WorkspaceSearchEntry {
                    path: "src/sub_b".into(),
                    kind: WorkspaceEntryKind::Dir,
                    size: None,
                },
                WorkspaceSearchEntry {
                    path: "src/a_file.rs".into(),
                    kind: WorkspaceEntryKind::File,
                    size: Some(2),
                },
                WorkspaceSearchEntry {
                    path: "src/z_file.rs".into(),
                    kind: WorkspaceEntryKind::File,
                    size: Some(5),
                },
            ]
        );
        // Non-empty rest searches recursively under the directory prefix only.
        assert_eq!(
            search_paths(&folder, "src/deep", None),
            ["src/sub_b/deep.rs"]
        );
        // Root `/` lists top-level direct children dirs-first.
        assert_eq!(
            search(&folder, "/", None),
            [
                WorkspaceSearchEntry {
                    path: "other".into(),
                    kind: WorkspaceEntryKind::Dir,
                    size: None,
                },
                WorkspaceSearchEntry {
                    path: "src".into(),
                    kind: WorkspaceEntryKind::Dir,
                    size: None,
                },
            ]
        );
        // Path escapes and symlinked drill-in targets yield nothing.
        assert!(search(&folder, "../", None).is_empty());
        assert!(search(&folder, "src/link_dir/", None).is_empty());
    }

    #[test]
    fn search_with_no_query_lists_every_file_and_honours_the_limit() {
        let folder = Folder::new("limit");
        for name in ["c.txt", "a.txt", "b.txt"] {
            folder.file(name, "");
        }
        assert_eq!(search_paths(&folder, "", Some(2)), ["a.txt", "b.txt"]);
        assert_eq!(
            search_paths(&folder, "", Some(0)),
            ["a.txt"],
            "a limit of 0 is raised to 1"
        );
    }

    #[test]
    fn search_rejects_a_long_query_and_a_missing_folder() {
        let state = AppState::open_in_memory().unwrap();
        let folder = Folder::new("bad");
        assert!(matches!(
            workspace_search_files_impl(&state, folder.path(), &"x".repeat(201), None),
            Err(AppError::Validation { .. })
        ));
        let gone = folder.0.join("gone");
        assert!(matches!(
            workspace_search_files_impl(&state, gone.to_str().unwrap(), "a", None),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn search_requires_bound_workspace_and_rejects_root_or_home() {
        let state = AppState::open_in_memory().unwrap();
        let folder = Folder::new("unbound");
        folder.file("src/main.rs", "fn main() {}");
        // Unbound folder is rejected.
        assert!(matches!(
            workspace_search_files_impl(&state, folder.path(), "", None),
            Err(AppError::Validation { .. })
        ));
        // Filesystem root and $HOME are always rejected by check_workspace.
        assert!(matches!(
            workspace_search_files_impl(&state, "/", "", None),
            Err(AppError::Validation { .. })
        ));
        if let Some(home) = std::env::var_os("HOME").and_then(|v| v.into_string().ok()) {
            assert!(matches!(
                workspace_search_files_impl(&state, &home, "", None),
                Err(AppError::Validation { .. })
            ));
        }
    }

    #[test]
    fn search_excludes_sensitive_files_and_case_insensitive_skipped_dirs() {
        let folder = Folder::new("sensitive-skip");
        folder.file("src/app.rs", "fn main() {}");
        folder.file(".env", "SECRET=1");
        folder.file(".env.local", "SECRET=2");
        folder.file(".env.d/override", "SECRET=3");
        folder.file("keys/id_rsa", "private");
        folder.file("keys/id_rsa.pub", "public");
        folder.file("certs/server.pem", "pem");
        folder.file(".npmrc", "//reg/:_authToken=abc");
        folder.file(".docker/config.json", "{}");
        folder.file(".GIT/config", "[core]");
        folder.file("NODE_MODULES/pkg/index.js", "");
        folder.file("Target/debug/bin", "");

        let paths = search_paths(&folder, "", Some(200));
        assert!(paths.contains(&"src/app.rs".to_owned()), "{paths:?}");
        assert!(paths.contains(&"keys/id_rsa.pub".to_owned()), "{paths:?}");
        for hidden in [
            ".env",
            ".env.local",
            ".env.d",
            "keys/id_rsa",
            "certs/server.pem",
            ".npmrc",
            ".docker/config.json",
            ".GIT/config",
            "NODE_MODULES/pkg/index.js",
            "Target/debug/bin",
        ] {
            assert!(
                !paths.iter().any(|p| p == hidden),
                "must not list {hidden}: {paths:?}"
            );
        }
        // Direct drill-in into case-variant skipped or sensitive dirs yields nothing.
        assert!(search(&folder, ".GIT/", None).is_empty());
        assert!(search(&folder, "NODE_MODULES/", None).is_empty());
        assert!(search(&folder, "Target/", None).is_empty());
        assert!(search(&folder, ".env.d/", None).is_empty());
    }

    #[test]
    fn search_ranks_exact_hit_first_even_beyond_2000_lower_ranked_matches() {
        let folder = Folder::new("rank-exact");
        // Create >2,000 lower-ranked subsequence matches before the exact hit in `z/`.
        let bulk = folder.0.join("a_bulk");
        fs::create_dir_all(&bulk).unwrap();
        for i in 0..2_050 {
            let name = format!("m_{i:04}_a_i_n._r_s.txt");
            fs::write(bulk.join(name), "").unwrap();
        }
        folder.file("z_dir/main.rs", "fn main() {}");

        let results = search(&folder, "main.rs", Some(5));
        assert_eq!(results.len(), 5);
        assert_eq!(
            results[0],
            WorkspaceSearchEntry {
                path: "z_dir/main.rs".into(),
                kind: WorkspaceEntryKind::File,
                size: Some(12),
            }
        );
    }

    #[test]
    fn nested_gitignore_anchors_rules_to_its_own_directory_and_supports_negation() {
        let folder = Folder::new("nested-gitignore");
        folder.file(".gitignore", "ignored_everywhere/\n");
        folder.file(".git/info/exclude", "/root_private/\n");
        folder.file("root_private/a.txt", "x");
        folder.file("sub/root_private/a.txt", "x");
        folder.file("sub/.gitignore", "/secrets/\n!ignored_everywhere/\n");
        folder.file("sub/secrets/key.txt", "k");
        folder.file("sub/nested/secrets/ok.txt", "ok");
        folder.file("secrets/ok.txt", "ok");
        folder.file("ignored_everywhere/nope.txt", "n");
        folder.file("sub/ignored_everywhere/kept.txt", "y");

        let root = fs::canonicalize(&folder.0).unwrap();
        // `/secrets/` in `sub/.gitignore` ignores `sub/secrets`, not root `secrets` or `sub/nested/secrets`.
        assert!(is_dir_ignored(&root, &root.join("sub/secrets")));
        assert!(!is_dir_ignored(&root, &root.join("secrets")));
        assert!(!is_dir_ignored(&root, &root.join("sub/nested/secrets")));
        // `/root_private/` in `.git/info/exclude` is anchored at repo root.
        assert!(is_dir_ignored(&root, &root.join("root_private")));
        assert!(!is_dir_ignored(&root, &root.join("sub/root_private")));
        // `!ignored_everywhere/` in `sub/.gitignore` overrides root `ignored_everywhere/`.
        assert!(is_dir_ignored(&root, &root.join("ignored_everywhere")));
        assert!(!is_dir_ignored(&root, &root.join("sub/ignored_everywhere")));
        // Drill-in search respects nested anchored `.gitignore` too.
        assert!(search(&folder, "sub/secrets/", None).is_empty());
        assert_eq!(
            search_paths(&folder, "sub/nested/secrets/", None),
            ["sub/nested/secrets/ok.txt"]
        );
    }

    #[test]
    fn ancestor_repo_gitignore_and_git_exclude_hide_subworkspace_dirs() {
        let repo = Folder::new("ancestor-gitignore");
        repo.file(".gitignore", "secrets/\n");
        repo.file(".git/info/exclude", "private_dir/\n");
        repo.file("sub/secrets/x", "top-secret");
        repo.file("sub/secrets/nested/deep.txt", "nested-secret");
        repo.file("sub/private_dir/y", "excluded");
        repo.file("sub/src/ok.rs", "fn ok() {}");

        let sub = fs::canonicalize(repo.0.join("sub")).unwrap();
        let sub_str = sub.to_str().unwrap();
        let state = AppState::open_in_memory().unwrap();
        crate::agent_service::agent_session_create_impl(
            &state,
            spanbay_agent::agent::model::AgentSessionInput {
                workspace_dir: Some(sub_str.to_owned()),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(is_dir_ignored(&sub, &sub.join("secrets")));
        assert!(is_dir_ignored(&sub, &sub.join("secrets/nested")));
        assert!(is_dir_ignored(&sub, &sub.join("private_dir")));
        assert!(!is_dir_ignored(&sub, &sub.join("src")));

        let all: Vec<String> = workspace_search_files_impl(&state, sub_str, "", None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        assert!(all.contains(&"src/ok.rs".to_owned()), "{all:?}");
        assert!(!all.iter().any(|path| path.contains("secrets")), "{all:?}");
        assert!(
            !all.iter().any(|path| path.contains("private_dir")),
            "{all:?}"
        );
        // Drilling directly into ancestor-ignored dirs yields nothing.
        assert!(
            workspace_search_files_impl(&state, sub_str, "secrets/", None)
                .unwrap()
                .is_empty()
        );
        assert!(
            workspace_search_files_impl(&state, sub_str, "secrets/x", None)
                .unwrap()
                .is_empty()
        );
        assert!(
            workspace_search_files_impl(&state, sub_str, "secrets/nested/", None)
                .unwrap()
                .is_empty()
        );
        assert!(
            workspace_search_files_impl(&state, sub_str, "private_dir/", None)
                .unwrap()
                .is_empty()
        );
        // `@folder` context also rejects the ancestor-ignored directory.
        for blocked in ["secrets", "secrets/nested"] {
            let folder_err = crate::agent_service::context_payload::context_parts(
                &state,
                Some(sub_str),
                None,
                &[spanbay_agent::agent::dto::ContextRef::Folder {
                    path: blocked.into(),
                }],
                spanbay_agent::agent::dto::ContextUse::Mention,
            )
            .unwrap_err();
            assert!(
                matches!(folder_err, AppError::Validation { .. }),
                "expected validation error for ancestor-ignored folder {blocked}, got {folder_err:?}"
            );
        }
    }
}
