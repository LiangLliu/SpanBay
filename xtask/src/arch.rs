//! Static architecture boundary enforcement (`cargo xtask check-arch`).
//!
//! Enforces strict 4-layer decoupling between Core (`crates/spanbay-*`),
//! UI-agnostic Desktop Host (`crates/spanbay-desktop`), and thin GPUI Renderer
//! (`crates/spanbay-gpui`):
//!   1. Core crates never depend on `spanbay-desktop`, `spanbay-gpui`, `gpui*`, or `tauri*`.
//!   2. `spanbay-desktop` never depends on `gpui*`, `tauri*`, or `objc2*`.
//!   3. Inside `spanbay-gpui/src/`: `gpui_kit::component` / `gpui_component` is quarantined
//!      inside `src/ui/` (and `src/app/` bootstrap); `src/views/` never imports `gpui_kit::component`,
//!      `spanbay_core::store`, or spawns `tokio::spawn` directly.
//!   4. Non-test view source files under `crates/spanbay-gpui/src/views/` stay <= 600 lines.
//!   5. `spanbay-app-state` (the composition root) and `spanbay-app-llm` never depend on the
//!      request use-cases of `spanbay-app` (decisions.md D-391), nor the root on any use-case crate.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use toml_edit::DocumentMut;

use crate::{err_line, out_line};

const MAX_VIEW_LINES: usize = 600;

/// Use-case crates each crate must not depend on (exact names; decisions.md D-391).
const FORBIDDEN_USE_CASE_DEPS: &[(&str, &[&str])] = &[
    (
        "spanbay-app-state",
        &[
            "spanbay-app",
            "spanbay-app-llm",
            "spanbay-app-agent",
            "spanbay-app-sync",
        ],
    ),
    ("spanbay-app-llm", &["spanbay-app"]),
];

fn dep_names(manifest_path: &Path) -> Result<Vec<String>, String> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let doc: DocumentMut = raw
        .parse()
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let mut names = Vec::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = doc.get(section).and_then(|v| v.as_table()) {
            for (k, _) in table {
                names.push(k.to_owned());
            }
        }
    }
    if let Some(targets) = doc.get("target").and_then(|v| v.as_table()) {
        for (_, target_val) in targets {
            if let Some(target_tbl) = target_val.as_table() {
                for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(table) = target_tbl.get(section).and_then(|v| v.as_table()) {
                        for (k, _) in table {
                            names.push(k.to_owned());
                        }
                    }
                }
            }
        }
    }
    Ok(names)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn is_test_only_cfg(trimmed: &str) -> bool {
    let Some(inner) = trimmed
        .strip_prefix("#[cfg(")
        .and_then(|s| s.strip_suffix(")]"))
        .map(str::trim)
    else {
        return false;
    };
    if inner == "test" {
        return true;
    }
    let Some(all_args) = inner.strip_prefix("all(").and_then(|s| s.strip_suffix(')')) else {
        return false;
    };
    all_args.split(',').any(|arg| arg.trim() == "test")
}

fn is_mod_decl(trimmed: &str) -> bool {
    if trimmed.starts_with("mod ") {
        return true;
    }
    let Some(rest) = trimmed.strip_prefix("pub") else {
        return false;
    };
    if rest.starts_with(" mod ") {
        return true;
    }
    rest.strip_prefix('(')
        .and_then(|s| s.split_once(')'))
        .is_some_and(|(_, tail)| tail.trim_start().starts_with("mod "))
}

/// Returns the 0-based line index where the first `#[cfg(test)]` or `#[cfg(all(test, ...))]`
/// attribute attached to a `mod` declaration begins.
fn test_module_start_line(content: &str) -> Option<usize> {
    let lines: Vec<&str> = content.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if !is_test_only_cfg(line.trim()) {
            continue;
        }
        let mut cursor = idx + 1;
        let mut in_attr = false;
        while cursor < lines.len() {
            let next = lines[cursor].trim();
            if in_attr {
                if next.ends_with(']') {
                    in_attr = false;
                }
                cursor += 1;
                continue;
            }
            if next.is_empty() || next.starts_with("//") {
                cursor += 1;
                continue;
            }
            if next.starts_with("#[") {
                if !next.ends_with(']') {
                    in_attr = true;
                }
                cursor += 1;
                continue;
            }
            if is_mod_decl(next) {
                return Some(idx);
            }
            break;
        }
    }
    None
}

fn code_lines_before_tests(content: &str) -> usize {
    test_module_start_line(content).unwrap_or_else(|| content.lines().count())
}

fn check_view_source(rel: &Path, content: &str, problems: &mut Vec<String>) {
    let code_lines = code_lines_before_tests(content);
    if code_lines > MAX_VIEW_LINES {
        problems.push(format!(
            "{}: {code_lines} non-test lines exceeds limit {MAX_VIEW_LINES}",
            rel.display()
        ));
    }
    for (idx, line) in content.lines().take(code_lines).enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        for (needle, reason) in [
            (
                "gpui_kit::component",
                "views must use `crate::ui::*` adapter instead of `gpui_kit::component` directly",
            ),
            (
                "gpui_component::",
                "views must use `crate::ui::*` adapter instead of `gpui_component` directly",
            ),
            (
                "spanbay_core::store",
                "views must go through `spanbay_desktop::core::app::*_impl` instead of `spanbay_core::store`",
            ),
            (
                "spanbay_desktop::core::store",
                "views must go through `spanbay_desktop::core::app::*_impl` instead of `spanbay_desktop::core::store`",
            ),
            (
                "core::store",
                "views must go through `spanbay_desktop::core::app::*_impl` instead of `core::store`",
            ),
            (
                "spanbay_store::",
                "views must go through `spanbay_desktop::core::app::*_impl` instead of `spanbay_store`",
            ),
            (
                "tokio::spawn",
                "views must schedule async work through `crate::bridge` / `spanbay_desktop`",
            ),
            (
                ".db()",
                "views must go through `crate::bridge` / `spanbay_desktop::core::app::*_impl` instead of accessing `.db()` directly",
            ),
        ] {
            if trimmed.contains(needle) {
                problems.push(format!("{}:{}: {reason}", rel.display(), idx + 1));
            }
        }
    }
    check_core_store_brace_imports(rel, content, code_lines, problems);
}

fn contains_ident_token(text: &str, ident: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|tok| tok == ident)
}

/// Catches `use ...core::{ ..., store, ... }` across single or multiple lines.
fn check_core_store_brace_imports(
    rel: &Path,
    content: &str,
    code_lines: usize,
    problems: &mut Vec<String>,
) {
    let mut brace_depth: usize = 0;
    let mut tracking_core = false;
    for (idx, line) in content.lines().take(code_lines).enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if !tracking_core {
            if let Some(pos) = code.find("core::{") {
                let after = &code[pos + "core::{".len()..];
                tracking_core = true;
                brace_depth = 1;
                for ch in after.chars() {
                    match ch {
                        '{' => brace_depth += 1,
                        '}' => {
                            brace_depth = brace_depth.saturating_sub(1);
                            if brace_depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let inside = after.split('}').next().unwrap_or(after);
                if contains_ident_token(inside, "store") {
                    problems.push(format!(
                        "{}:{}: views must go through `spanbay_desktop::core::app::*_impl` instead of importing `core::{{store}}`",
                        rel.display(),
                        idx + 1
                    ));
                }
                if brace_depth == 0 {
                    tracking_core = false;
                }
            }
        } else {
            let inside = code.split('}').next().unwrap_or(code);
            if contains_ident_token(inside, "store") {
                problems.push(format!(
                    "{}:{}: views must go through `spanbay_desktop::core::app::*_impl` instead of importing `core::{{store}}`",
                    rel.display(),
                    idx + 1
                ));
            }
            for ch in code.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => {
                        brace_depth = brace_depth.saturating_sub(1);
                        if brace_depth == 0 {
                            tracking_core = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn check_crate_deps(
    crates_dir: &Path,
    crate_name: &str,
    forbidden_prefixes: &[&str],
    problems: &mut Vec<String>,
) {
    let manifest = crates_dir.join(crate_name).join("Cargo.toml");
    if !manifest.exists() {
        return;
    }
    match dep_names(&manifest) {
        Ok(deps) => {
            for dep in deps {
                if forbidden_prefixes
                    .iter()
                    .any(|prefix| dep == *prefix || dep.starts_with(prefix))
                {
                    problems.push(format!(
                        "{}: forbidden dependency `{dep}` violates layer boundary",
                        manifest.display()
                    ));
                }
            }
        }
        Err(e) => problems.push(e),
    }
}

fn check_exact_deps(
    crates_dir: &Path,
    crate_name: &str,
    forbidden: &[&str],
    problems: &mut Vec<String>,
) {
    let manifest = crates_dir.join(crate_name).join("Cargo.toml");
    match dep_names(&manifest) {
        Ok(deps) => {
            for dep in deps.iter().filter(|dep| forbidden.contains(&dep.as_str())) {
                problems.push(format!(
                    "{}: forbidden dependency `{dep}` (the composition root and LLM use-cases stay below the request use-cases)",
                    manifest.display()
                ));
            }
        }
        Err(e) => problems.push(e),
    }
}

pub fn check_all(root: &Path) -> Result<usize, Vec<String>> {
    let mut problems = Vec::new();
    let crates_dir = root.join("crates");
    let mut checked_crates = 0usize;

    if let Ok(entries) = fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || !path.join("Cargo.toml").exists() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            checked_crates += 1;
            match name {
                "spanbay-desktop" => {
                    check_crate_deps(
                        &crates_dir,
                        name,
                        &["gpui", "tauri", "objc2", "spanbay-gpui"],
                        &mut problems,
                    );
                }
                "spanbay-gpui" => {
                    check_crate_deps(&crates_dir, name, &["tauri", "rusqlite"], &mut problems);
                }
                _ => {
                    // Core domain crates: completely UI-agnostic.
                    check_crate_deps(
                        &crates_dir,
                        name,
                        &["spanbay-desktop", "spanbay-gpui", "gpui", "tauri"],
                        &mut problems,
                    );
                    if let Some((_, forbidden)) = FORBIDDEN_USE_CASE_DEPS
                        .iter()
                        .find(|(crate_name, _)| *crate_name == name)
                    {
                        check_exact_deps(&crates_dir, name, forbidden, &mut problems);
                    }
                }
            }
        }
    }

    // Enforce source-level boundaries inside `crates/spanbay-gpui/src/views`.
    let views_dir = crates_dir.join("spanbay-gpui/src/views");
    if views_dir.exists() {
        let mut files = Vec::new();
        collect_rs_files(&views_dir, &mut files);
        for file in files {
            let Ok(content) = fs::read_to_string(&file) else {
                continue;
            };
            let rel = file.strip_prefix(root).unwrap_or(&file);
            check_view_source(rel, &content, &mut problems);
        }
    }

    if problems.is_empty() {
        Ok(checked_crates)
    } else {
        Err(problems)
    }
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if !args.is_empty() {
        err_line("usage: cargo xtask check-arch");
        return ExitCode::from(2);
    }
    match check_all(root) {
        Ok(n) => {
            out_line(&format!(
                "arch ok: {n} workspace crates satisfy 4-layer UI/core isolation"
            ));
            ExitCode::SUCCESS
        }
        Err(problems) => {
            for p in &problems {
                err_line(&format!("arch error: {p}"));
            }
            err_line(&format!(
                "check-arch failed with {} issue(s)",
                problems.len()
            ));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo_root;

    #[test]
    fn workspace_obeys_layer_isolation() {
        let n = check_all(&repo_root()).expect("workspace crates must obey layer isolation");
        assert!(n >= 20, "expected at least 20 workspace crates, got {n}");
    }

    #[test]
    fn test_support_item_attr_does_not_bypass_view_boundary_checks() {
        let src = r#"
#[cfg(any(test, feature = "test-support"))]
use crate::bridge::runtime;

fn prod_code(state: &AppState) {
    let _ = state.db();
}

#[cfg(all(test, feature = "test-support"))]
// test module comment
#[allow(dead_code)]
mod ui_tests {
    fn allowed_in_test_mod(state: &AppState) {
        let _ = state.db();
    }
}
"#;
        let mut problems = Vec::new();
        check_view_source(Path::new("views/sample.rs"), src, &mut problems);
        assert_eq!(
            problems.len(),
            1,
            "expected only prod_code `.db()` to fail, got: {problems:?}"
        );
        assert!(
            problems[0].contains(":6:"),
            "expected violation on line 6, got: {}",
            problems[0]
        );
        assert_eq!(code_lines_before_tests(src), 8);
    }

    #[test]
    fn cfg_test_non_mod_item_does_not_truncate_scan() {
        let src = r#"
#[cfg(test)]
fn helper() {}

fn prod_after_helper() {
    let _ = tokio::spawn(async {});
}
"#;
        let mut problems = Vec::new();
        check_view_source(Path::new("views/sample.rs"), src, &mut problems);
        assert_eq!(problems.len(), 1, "got: {problems:?}");
        assert!(problems[0].contains(":6:"), "got: {}", problems[0]);
    }

    #[test]
    fn view_boundary_blocks_desktop_core_store_and_brace_imports() {
        let src = r#"
use spanbay_desktop::core::store::workspace;
use spanbay_desktop::core::{app::AppState, store};
use spanbay_core::{
    error::AppError,
    store::Db,
};
// Restore/stored identifiers must not false-positive.
use spanbay_desktop::core::{app::history_restore_many_impl, client_config::RestoreOutcome};
"#;
        let mut problems = Vec::new();
        check_view_source(Path::new("views/sample.rs"), src, &mut problems);
        assert!(
            problems.iter().any(|p| p.contains(":2:")),
            "expected line 2 spanbay_desktop::core::store hit, got: {problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains(":3:")),
            "expected line 3 single-line core::{{store}} hit, got: {problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains(":6:")),
            "expected line 6 multi-line core::{{store}} hit, got: {problems:?}"
        );
        assert!(
            !problems.iter().any(|p| p.contains(":9:")),
            "expected line 9 Restore/restore not to trigger, got: {problems:?}"
        );
    }
}
