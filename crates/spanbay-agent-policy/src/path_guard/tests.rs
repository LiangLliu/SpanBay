//! Tests of path confinement: workspace escapes, symlinks, denied locations and the paths that
//! always ask.

use std::fs;
use std::path::{Path, PathBuf};

use spanbay_base::error::AppError;

use super::*;
use spanbay_base::test_support::TempDir;

fn is_validation(result: &Result<PathBuf, AppError>) -> bool {
    matches!(result, Err(AppError::Validation { .. }))
}

#[test]
fn traversal_and_absolute_paths_outside_the_workspace_are_rejected() {
    let dir = TempDir::new("fs");
    let workspace = dir.path().join("ws");
    fs::create_dir(&workspace).unwrap();
    dir.file("secret.txt", "s");
    for candidate in [
        "../../etc/passwd",
        "../secret.txt",
        "sub/../../secret.txt",
        "/etc/passwd",
    ] {
        assert!(
            is_validation(&resolve_workspace_path(&workspace, candidate, false)),
            "{candidate}"
        );
        assert!(
            is_validation(&resolve_workspace_path(&workspace, candidate, true)),
            "{candidate}"
        );
    }
    let outside = dir.path().join("secret.txt");
    assert!(is_validation(&resolve_workspace_path(
        &workspace,
        outside.to_str().unwrap(),
        false
    )));
}

#[test]
fn relative_and_inside_absolute_paths_resolve_below_the_workspace() {
    let dir = TempDir::new("fs");
    let file = dir.file("a/b.txt", "x");
    let resolved = resolve_workspace_path(dir.path(), "a/../a/./b.txt", false).unwrap();
    assert_eq!(resolved, file);
    let absolute = resolve_workspace_path(dir.path(), file.to_str().unwrap(), false).unwrap();
    assert_eq!(absolute, file);
    // A file that does not exist yet resolves for a write, not for a read.
    let new = resolve_workspace_path(dir.path(), "new/dir/c.txt", true).unwrap();
    assert_eq!(new, dir.path().join("new/dir/c.txt"));
    assert!(is_validation(&resolve_workspace_path(
        dir.path(),
        "new/dir/c.txt",
        false
    )));
    assert!(is_validation(&resolve_workspace_path(
        dir.path(),
        "a\0b",
        true
    )));
}

#[cfg(unix)]
#[test]
fn symlinks_pointing_outside_are_rejected_for_reads_and_creates() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("fs");
    let outside = dir.path().join("outside");
    let workspace = dir.path().join("ws");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    fs::write(outside.join("secret.txt"), "s").unwrap();
    symlink(&outside, workspace.join("link")).unwrap();
    symlink(outside.join("secret.txt"), workspace.join("file-link")).unwrap();
    symlink(outside.join("missing"), workspace.join("dangling")).unwrap();
    for (candidate, for_write) in [
        ("link/secret.txt", false),
        ("file-link", false),
        ("link/new.txt", true),
        ("link/new/deeper.txt", true),
        ("dangling", true),
        ("file-link", true),
    ] {
        assert!(
            is_validation(&resolve_workspace_path(&workspace, candidate, for_write)),
            "{candidate} write={for_write}"
        );
    }
    assert!(!outside.join("new.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_inside_the_workspace_is_followed() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("fs");
    let real = dir.file("real/x.txt", "x");
    symlink(dir.path().join("real"), dir.path().join("alias")).unwrap();
    assert_eq!(
        resolve_workspace_path(dir.path(), "alias/x.txt", false).unwrap(),
        real
    );
}

#[test]
fn the_data_root_and_credential_directories_are_always_denied() {
    let dir = TempDir::new("fs");
    let home = dir.path().to_path_buf();
    let data = dir.path().join("data");
    dir.file("data/spanbay.sqlite3", "db");
    dir.file(".ssh/id_rsa", "key");
    dir.file(".aws/credentials", "c");
    dir.file(".gnupg/pubring.kbx", "g");
    dir.file("ok.txt", "ok");
    let guard = PathGuard::new(Some(&data), Some(&home));
    let workspace = canonical_workspace(dir.path()).unwrap();
    for candidate in [
        "data/spanbay.sqlite3",
        "data",
        ".ssh/id_rsa",
        ".ssh",
        ".aws/credentials",
        ".gnupg/pubring.kbx",
        ".ssh/new_key",
    ] {
        for for_write in [false, true] {
            let result = guard.resolve(&workspace, candidate, for_write);
            assert!(
                is_validation(&result),
                "{candidate} write={for_write}: {result:?}"
            );
        }
    }
    let absolute = home.join(".ssh/id_rsa");
    assert!(is_validation(&guard.resolve(
        &workspace,
        absolute.to_str().unwrap(),
        false
    )));
    assert!(guard.resolve(&workspace, "ok.txt", false).is_ok());
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn case_mismatched_workspace_prefix_is_reanchored_to_canonical_workspace() {
    let dir = TempDir::new("fs");
    let ws = dir.path().join("MixedCaseWs");
    fs::create_dir_all(ws.join("sub")).unwrap();
    fs::write(ws.join("sub/file.txt"), "ok").unwrap();
    let canonical_ws = canonical_workspace(&ws).unwrap();
    let lower_candidate = canonical_ws
        .parent()
        .unwrap()
        .join("mixedcasews/sub/file.txt");
    let guard = PathGuard::new(None, None);
    let resolved = guard
        .resolve_with_requested(&canonical_ws, lower_candidate.to_str().unwrap(), false)
        .unwrap();
    assert!(resolved.requested.starts_with(&canonical_ws));
    assert_eq!(
        relative_display(&canonical_ws, &resolved.requested),
        "sub/file.txt"
    );
}

#[test]
fn a_workspace_that_is_a_protected_directory_is_denied() {
    let dir = TempDir::new("fs");
    let ssh = dir.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::write(ssh.join("config"), "c").unwrap();
    let guard = PathGuard::new(None, Some(dir.path()));
    let workspace = canonical_workspace(&ssh).unwrap();
    assert!(is_validation(&guard.resolve(&workspace, "config", false)));
    assert!(is_validation(&guard.resolve(&workspace, "fresh", true)));
    let data = PathGuard::new(Some(&ssh), None);
    assert!(is_validation(&data.resolve(&workspace, "config", false)));
}

#[test]
fn protected_files_ask_even_under_auto_all() {
    let ws = Path::new("/w");
    let reason = |path: &str, write: bool| approval_reason(ws, &ws.join(path), write);
    for path in [
        ".env",
        ".env.local",
        "sub/.env.production",
        ".ENV",
        ".env.d/secret",
        "sub/.ENV.d/nested/key",
        "a/.envrc.d/x",
    ] {
        assert!(reason(path, false).is_some(), "read {path}");
        assert!(reason(path, true).is_some(), "write {path}");
    }
    for path in [
        ".git/hooks/pre-commit",
        "pkg/.git/hooks/x",
        ".claude/settings.json",
        ".agents/skill.md",
        ".zshrc",
        ".bashrc",
        ".profile",
        ".zprofile",
        ".GIT/HOOKS/pre-push",
    ] {
        assert!(reason(path, true).is_some(), "write {path}");
        assert!(reason(path, false).is_none(), "read {path}");
    }
    for path in [
        "src/main.rs",
        ".gitignore",
        ".git/HEAD",
        "environment.md",
        "a/env.d/x",
        "id_rsa.pub",
        "docs/identity.md",
    ] {
        assert!(reason(path, true).is_none(), "{path}");
        assert!(reason(path, false).is_none(), "read {path}");
    }
}

#[test]
fn credential_files_ask_on_reads_and_writes() {
    let ws = Path::new("/w");
    let reason = |path: &str, write: bool| approval_reason(ws, &ws.join(path), write);
    for path in [
        ".git/config",
        "sub/.git/config",
        ".git-credentials",
        ".npmrc",
        "pkg/.PYPIRC",
        ".netrc",
        ".docker/config.json",
        "id_ed25519",
        "id_ed25519_work",
        "id_ed25519_sk",
        "id_ecdsa",
        "id_ecdsa_sk",
        "id_dsa",
        "keys/id_rsa",
        "keys/id_rsa-deploy",
        "keys/id_rsa.key",
        "cert.pem",
        "KEY.P12",
    ] {
        assert!(reason(path, false).is_some(), "read {path}");
        assert!(reason(path, true).is_some(), "write {path}");
    }
    // The grep walk skips them like `.env`, so a content search never reads them silently.
    assert!(reason("config.json", false).is_none());
    for benign in [
        "id_card.png",
        "src/id_generator.rs",
        "id_rsa_work.pub",
        "id_ed25519_sk.pub",
    ] {
        assert!(reason(benign, false).is_none(), "read {benign}");
        assert!(reason(benign, true).is_none(), "write {benign}");
    }
}
