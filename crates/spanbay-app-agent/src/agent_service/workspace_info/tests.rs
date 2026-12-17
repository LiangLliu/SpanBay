use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::*;

/// A canonical temp folder, removed with its guard.
struct Folder(
    PathBuf,
    #[expect(dead_code, reason = "held so the folder goes when the guard drops")] tempfile::TempDir,
);

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self(fs::canonicalize(dir.path()).unwrap(), dir)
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

/// A fresh state that trusts `path` (only a trusted folder reports its branch).
fn trusting(path: &str) -> AppState {
    let state = AppState::open_in_memory().unwrap();
    crate::agent_service::agent_folder_trust_set(&state, path, true).unwrap();
    state
}

#[test]
fn saf3_only_a_trusted_folder_reports_its_branch() {
    let folder = Folder::new();
    folder.file(".git/HEAD", "ref: refs/heads/main\n");
    let state = AppState::open_in_memory().unwrap();
    let info = agent_workspace_info(&state, folder.path()).unwrap();
    assert!(!info.trusted && info.git_branch.is_none());
    let info = agent_workspace_info(&trusting(folder.path()), folder.path()).unwrap();
    assert_eq!(info.git_branch.as_deref(), Some("main"));
}

#[test]
fn info_reads_branch_instructions_and_skill_folders() {
    let folder = Folder::new();
    folder.file(".git/HEAD", "ref: refs/heads/feature/chat\n");
    folder.file("CLAUDE.md", "rules");
    folder.file(
        ".agents/skills/alpha/SKILL.md",
        "---\nname: alpha\n---\nbody",
    );
    let info = agent_workspace_info(&trusting(folder.path()), folder.path()).unwrap();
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
    let info = agent_workspace_info(&trusting(folder.path()), folder.path()).unwrap();
    assert_eq!(info.instructions_file.as_deref(), Some("AGENTS.md"));
    assert_eq!(info.git_branch.as_deref(), Some("0123456"));
    assert!(info.git_detached);
}

#[test]
fn info_follows_a_worktree_pointer_and_an_ancestor_repository() {
    let folder = Folder::new();
    folder.file("real/HEAD", "ref: refs/heads/wt\n");
    folder.file("tree/.git", "gitdir: ../real\n");
    let tree = folder.0.join("tree");
    let info =
        agent_workspace_info(&trusting(tree.to_str().unwrap()), tree.to_str().unwrap()).unwrap();
    assert_eq!(info.git_branch.as_deref(), Some("wt"));

    folder.file(".git/HEAD", "ref: refs/heads/main\n");
    folder.file("pkg/src/lib.rs", "");
    let src = folder.0.join("pkg/src");
    let info =
        agent_workspace_info(&trusting(src.to_str().unwrap()), src.to_str().unwrap()).unwrap();
    assert_eq!(info.git_branch.as_deref(), Some("main"));
}

#[test]
fn info_of_a_missing_folder_says_so_and_a_relative_path_is_refused() {
    let folder = Folder::new();
    let missing = folder.0.join("gone");
    let info = agent_workspace_info(
        &AppState::open_in_memory().unwrap(),
        missing.to_str().unwrap(),
    )
    .unwrap();
    assert!(!info.exists);
    assert!(info.git_branch.is_none() && info.skill_dirs.is_empty());
    assert!(matches!(
        agent_workspace_info(&AppState::open_in_memory().unwrap(), "relative/dir"),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn a_skill_folder_that_leaves_the_workspace_is_not_reported() {
    let outside = Folder::new();
    outside.file("skills/x/SKILL.md", "---\nname: x\n---\n");
    let folder = Folder::new();
    fs::create_dir_all(folder.0.join(".claude")).unwrap();
    symlink(outside.0.join("skills"), folder.0.join(".claude/skills")).unwrap();
    assert!(
        agent_workspace_info(&AppState::open_in_memory().unwrap(), folder.path())
            .unwrap()
            .skill_dirs
            .is_empty()
    );
}

fn bound_state(folder: &Folder) -> AppState {
    let state = AppState::open_in_memory().unwrap();
    crate::agent_service::agent_session_create(
        &state,
        spanbay_model::agent::AgentSessionInput {
            workspace_dir: Some(folder.path().to_owned()),
            ..Default::default()
        },
    )
    .unwrap();
    state
}

fn search(folder: &Folder, query: &str, limit: Option<u32>) -> Vec<WorkspaceSearchEntry> {
    let state = bound_state(folder);
    workspace_search_files(&state, folder.path(), query, limit).unwrap()
}

fn search_paths(folder: &Folder, query: &str, limit: Option<u32>) -> Vec<String> {
    search(folder, query, limit)
        .into_iter()
        .map(|entry| entry.path)
        .collect()
}

#[test]
fn search_ranks_name_hits_first_returns_dirs_and_skips_bulky_and_linked_folders() {
    let folder = Folder::new();
    folder.file("src/app/main.rs", "");
    folder.file("src/app/domain/model.rs", "");
    folder.file("docs/main-notes.md", "");
    folder.file("node_modules/main.js", "");
    folder.file("target/debug/main", "");
    folder.file(".git/main", "");
    let outside = Folder::new();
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
    let folder = Folder::new();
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
    let folder = Folder::new();
    folder.file("src/z_file.rs", "hello");
    folder.file("src/a_file.rs", "ab");
    folder.file("src/sub_b/deep.rs", "");
    folder.file("src/sub_a/nested/file.rs", "");
    folder.file("other/main.rs", "");
    let outside = Folder::new();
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
    let folder = Folder::new();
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
    let folder = Folder::new();
    assert!(matches!(
        workspace_search_files(&state, folder.path(), &"x".repeat(201), None),
        Err(AppError::Validation { .. })
    ));
    let gone = folder.0.join("gone");
    assert!(matches!(
        workspace_search_files(&state, gone.to_str().unwrap(), "a", None),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn search_requires_bound_workspace_and_rejects_root_or_home() {
    let state = AppState::open_in_memory().unwrap();
    let folder = Folder::new();
    folder.file("src/main.rs", "fn main() {}");
    // Unbound folder is rejected.
    assert!(matches!(
        workspace_search_files(&state, folder.path(), "", None),
        Err(AppError::Validation { .. })
    ));
    // Filesystem root and $HOME are always rejected by check_workspace.
    assert!(matches!(
        workspace_search_files(&state, "/", "", None),
        Err(AppError::Validation { .. })
    ));
    if let Some(home) = std::env::var_os("HOME").and_then(|v| v.into_string().ok()) {
        assert!(matches!(
            workspace_search_files(&state, &home, "", None),
            Err(AppError::Validation { .. })
        ));
    }
}

#[test]
fn search_excludes_sensitive_files_and_case_insensitive_skipped_dirs() {
    let folder = Folder::new();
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
    let folder = Folder::new();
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
    let folder = Folder::new();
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
    let repo = Folder::new();
    repo.file(".gitignore", "secrets/\n");
    repo.file(".git/info/exclude", "private_dir/\n");
    repo.file("sub/secrets/x", "top-secret");
    repo.file("sub/secrets/nested/deep.txt", "nested-secret");
    repo.file("sub/private_dir/y", "excluded");
    repo.file("sub/src/ok.rs", "fn ok() {}");

    let sub = fs::canonicalize(repo.0.join("sub")).unwrap();
    let sub_str = sub.to_str().unwrap();
    let state = AppState::open_in_memory().unwrap();
    crate::agent_service::agent_session_create(
        &state,
        spanbay_model::agent::AgentSessionInput {
            workspace_dir: Some(sub_str.to_owned()),
            ..Default::default()
        },
    )
    .unwrap();

    assert!(is_dir_ignored(&sub, &sub.join("secrets")));
    assert!(is_dir_ignored(&sub, &sub.join("secrets/nested")));
    assert!(is_dir_ignored(&sub, &sub.join("private_dir")));
    assert!(!is_dir_ignored(&sub, &sub.join("src")));

    let all: Vec<String> = workspace_search_files(&state, sub_str, "", None)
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
        workspace_search_files(&state, sub_str, "secrets/", None)
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace_search_files(&state, sub_str, "secrets/x", None)
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace_search_files(&state, sub_str, "secrets/nested/", None)
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace_search_files(&state, sub_str, "private_dir/", None)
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
