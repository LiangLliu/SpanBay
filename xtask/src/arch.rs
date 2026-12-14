//! Static architecture boundary enforcement (`cargo xtask check-arch`).
//!
//! Enforces strict 4-layer decoupling between Core (`crates/spanbay-*`),
//! UI-agnostic Desktop Host (`crates/spanbay-desktop`), and thin GPUI Renderer
//! (`crates/spanbay-gpui`):
//!   1. Core crates never depend on `spanbay-desktop`, `spanbay-gpui`, `gpui*`, or `tauri*`.
//!   2. `spanbay-desktop` never depends on `gpui*`, `tauri*`, or `objc2*` directly (renamed
//!      `package = "…"` entries included; `rfd` / `arboard` still pull `objc2` in on macOS).
//!   3. Inside `spanbay-gpui/src/`: `gpui_kit::component` / `gpui_component` is quarantined
//!      inside `src/ui/` (and `src/app/` bootstrap); `src/views/` never imports `gpui_kit::component`,
//!      `spanbay_core::store`, uses any `tokio` path, or calls `.db()` / `.db_blocking()`.
//!   4. Non-test view source files under `crates/spanbay-gpui/src/views/` stay <= 600 lines.
//!   5. `spanbay-app-state` (the composition root) and `spanbay-app-llm` never depend on the
//!      request use-cases of `spanbay-app` (decisions.md D-391), nor the root on any use-case crate.
//!   6. Only `spanbay-store` depends on `rusqlite`.
//!   7. No other crate's product code (outside test files and inline `#[cfg(test)]` modules)
//!      carries SQL DDL: schema changes belong to `spanbay-store`.
//!   8. `spanbay-agent-policy` (the agent's permission, path, secret and envelope decisions) has
//!      no direct dependency that reaches the network, the database, a model or an async runtime:
//!      no `reqwest*`, `rusqlite`, `spanbay-store`, `spanbay-llm*` or `tokio*`.
//!   9. Balance modules (`spanbay-llm-domain/src/llm/balance_state` and
//!      `spanbay-llm-ops/src/llm/balance`) carry no redaction pattern of their own (they use
//!      `spanbay_base::secrets`), and `spanbay-model/src/variables.rs` keeps
//!      `dynamic_variable_names()` aligned with the arms of `dynamic_variable`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use toml_edit::DocumentMut;

use crate::{err_line, out_line};

const MAX_VIEW_LINES: usize = 600;

/// The one crate that owns SQLite: its driver and every schema statement.
const STORE_CRATE: &str = "spanbay-store";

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

/// Pure policy crates and the dependency prefixes they must not name directly: a decision there
/// sees only its arguments, never the network, the database, a model or an async runtime.
/// (`spanbay-base` still pulls `tokio` in transitively; only direct dependencies are refused.)
const PURE_CRATE_FORBIDDEN_DEPS: &[(&str, &[&str])] = &[(
    "spanbay-agent-policy",
    &[
        "reqwest",
        "rusqlite",
        "spanbay-store",
        "spanbay-llm",
        "tokio",
    ],
)];

/// Root `[workspace.dependencies]` keys renamed with `package = "…"`, key -> real package.
type Renames = BTreeMap<String, String>;

const DEP_SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

fn parse_manifest(manifest_path: &Path) -> Result<DocumentMut, String> {
    fs::read_to_string(manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?
        .parse()
        .map_err(|e| format!("{}: {e}", manifest_path.display()))
}

fn workspace_renames(doc: &DocumentMut) -> Renames {
    let mut renames = Renames::new();
    if let Some(table) = doc
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table_like())
    {
        for (key, item) in table.iter() {
            if let Some(package) = item.get("package").and_then(|p| p.as_str()) {
                renames.insert(key.to_owned(), package.to_owned());
            }
        }
    }
    renames
}

/// Every dependency key plus the real package behind a `package = "…"` rename (direct, or
/// inherited through `workspace = true`), so `ui = { package = "gpui" }` cannot hide a crate.
fn dep_names_in(doc: &DocumentMut, renames: &Renames) -> Vec<String> {
    let mut names = Vec::new();
    let mut push_table = |table: &dyn toml_edit::TableLike| {
        for (key, item) in table.iter() {
            names.push(key.to_owned());
            if let Some(package) = item.get("package").and_then(|p| p.as_str()) {
                names.push(package.to_owned());
            } else if item.get("workspace").and_then(|w| w.as_bool()) == Some(true)
                && let Some(package) = renames.get(key)
            {
                names.push(package.clone());
            }
        }
    };
    for section in DEP_SECTIONS {
        if let Some(table) = doc.get(section).and_then(|v| v.as_table_like()) {
            push_table(table);
        }
    }
    if let Some(targets) = doc.get("target").and_then(|v| v.as_table_like()) {
        for (_, target_val) in targets.iter() {
            for section in DEP_SECTIONS {
                if let Some(table) = target_val.get(section).and_then(|v| v.as_table_like()) {
                    push_table(table);
                }
            }
        }
    }
    names
}

fn dep_names(manifest_path: &Path, renames: &Renames) -> Result<Vec<String>, String> {
    Ok(dep_names_in(&parse_manifest(manifest_path)?, renames))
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

/// Returns the 0-based line index where the trailing inline test module begins: a column-0
/// `#[cfg(test)]` / `#[cfg(all(test, ...))]` attribute on a column-0 `mod name {` whose body runs
/// to the end of the file (every later line indented, then one closing `}`). An external
/// `mod name;` or a test block followed by more items exempts nothing, so production code after
/// it is still counted and scanned.
fn test_module_start_line(content: &str) -> Option<usize> {
    let lines: Vec<&str> = content.lines().collect();
    let last_code = lines.iter().rposition(|line| !line.trim().is_empty())?;
    for (idx, line) in lines.iter().enumerate() {
        if line.starts_with(char::is_whitespace) || !is_test_only_cfg(line.trim()) {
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
                let decl = lines[cursor];
                if !decl.starts_with(char::is_whitespace)
                    && decl.trim_end().ends_with('{')
                    && cursor < last_code
                    && runs_to_end_of_file(&lines[cursor + 1..=last_code])
                {
                    return Some(idx);
                }
            }
            break;
        }
    }
    None
}

/// The lines after `mod name {` hold only test modules up to the end of the file: column-0 lines
/// are closing braces, comments, attributes, or `mod name {` right after a test-only `cfg`, and
/// the last line closes a module.
fn runs_to_end_of_file(body: &[&str]) -> bool {
    if body.last().is_none_or(|last| last.trim_end() != "}") {
        return false;
    }
    let mut test_cfg_pending = false;
    for line in body {
        if line.trim().is_empty() || line.starts_with(char::is_whitespace) {
            continue;
        }
        let trimmed = line.trim_end();
        if trimmed == "}" || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with("#[") {
            test_cfg_pending |= is_test_only_cfg(trimmed);
            continue;
        }
        if test_cfg_pending && is_mod_decl(trimmed) && trimmed.ends_with('{') {
            test_cfg_pending = false;
            continue;
        }
        return false;
    }
    true
}

pub(crate) fn code_lines_before_tests(content: &str) -> usize {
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
                "views must go through `spanbay_desktop::core::app::*` instead of `spanbay_core::store`",
            ),
            (
                "spanbay_desktop::core::store",
                "views must go through `spanbay_desktop::core::app::*` instead of `spanbay_desktop::core::store`",
            ),
            (
                "core::store",
                "views must go through `spanbay_desktop::core::app::*` instead of `core::store`",
            ),
            (
                "spanbay_store::",
                "views must go through `spanbay_desktop::core::app::*` instead of `spanbay_store`",
            ),
            (
                ".db()",
                "views must go through `crate::bridge` / `spanbay_desktop::core::app::*` instead of accessing `.db()` directly",
            ),
            (
                ".db_blocking(",
                "views must go through `crate::bridge` / `spanbay_desktop::core::app::*` instead of accessing `.db_blocking()` directly",
            ),
        ] {
            if trimmed.contains(needle) {
                problems.push(format!("{}:{}: {reason}", rel.display(), idx + 1));
            }
        }
        // Any `tokio` path (`tokio::spawn`, `tokio::task::spawn`, `use tokio::{spawn}`, aliases):
        // views schedule async work only through `crate::bridge` / `spanbay_desktop`.
        if contains_ident_token(trimmed.split("//").next().unwrap_or(trimmed), "tokio") {
            problems.push(format!(
                "{}:{}: views must schedule async work through `crate::bridge` / `spanbay_desktop` instead of using `tokio` directly",
                rel.display(),
                idx + 1
            ));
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
                        "{}:{}: views must go through `spanbay_desktop::core::app::*` instead of importing `core::{{store}}`",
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
                    "{}:{}: views must go through `spanbay_desktop::core::app::*` instead of importing `core::{{store}}`",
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
    renames: &Renames,
    problems: &mut Vec<String>,
) {
    let manifest = crates_dir.join(crate_name).join("Cargo.toml");
    if !manifest.exists() {
        return;
    }
    match dep_names(&manifest, renames) {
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
    renames: &Renames,
    problems: &mut Vec<String>,
) {
    let manifest = crates_dir.join(crate_name).join("Cargo.toml");
    match dep_names(&manifest, renames) {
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

fn check_exact_deps_named(
    crates_dir: &Path,
    crate_name: &str,
    forbidden: &str,
    renames: &Renames,
    problems: &mut Vec<String>,
) {
    let manifest = crates_dir.join(crate_name).join("Cargo.toml");
    match dep_names(&manifest, renames) {
        Ok(deps) if deps.iter().any(|dep| dep == forbidden) => problems.push(format!(
            "{}: forbidden dependency `{forbidden}` (only {STORE_CRATE} talks to SQLite)",
            manifest.display()
        )),
        Ok(_) => {}
        Err(e) => problems.push(e),
    }
}

/// Test files by name: `tests.rs`, `test_*.rs`, `tests_*.rs`, `*_tests.rs`, `*_test.rs`, and
/// anything under a `tests/`, `testing/` or `target/` directory.
fn is_test_file(path: &Path) -> bool {
    let in_test_dir = path.components().any(|part| {
        matches!(
            part.as_os_str().to_str(),
            Some("tests" | "testing" | "target")
        )
    });
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    in_test_dir
        || stem == "tests"
        || stem.starts_with("test_")
        || stem.starts_with("tests_")
        || stem.ends_with("_tests")
        || stem.ends_with("_test")
}

/// The lines of `source` outside inline `#[cfg(test)] mod name { … }` blocks (by brace depth),
/// numbered from 1.
fn product_lines(source: &str) -> Vec<(usize, &str)> {
    let mut kept = Vec::new();
    let (mut pending, mut depth) = (false, 0usize);
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if depth > 0 {
            depth = (depth + line.matches('{').count()).saturating_sub(line.matches('}').count());
            continue;
        }
        if trimmed == "#[cfg(test)]" {
            pending = true;
            continue;
        }
        if pending && trimmed.starts_with("#[") {
            continue;
        }
        if std::mem::take(&mut pending) && trimmed.contains("mod ") && trimmed.ends_with('{') {
            depth = 1;
            continue;
        }
        kept.push((index + 1, line));
    }
    kept
}

/// `CREATE [TEMP|UNIQUE|VIRTUAL…] TABLE|INDEX|TRIGGER|VIEW`, `ALTER TABLE`, `DROP <kind>`.
fn has_ddl(line: &str) -> bool {
    const KINDS: [&str; 4] = ["TABLE", "INDEX", "TRIGGER", "VIEW"];
    const MODIFIERS: [&str; 4] = ["TEMP", "TEMPORARY", "UNIQUE", "VIRTUAL"];
    let words: Vec<String> = line
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    words.iter().enumerate().any(|(at, word)| {
        let mut rest = words[at + 1..].iter().map(String::as_str);
        match word.as_str() {
            "CREATE" => rest
                .find(|next| !MODIFIERS.contains(next))
                .is_some_and(|kind| KINDS.contains(&kind)),
            "ALTER" => rest.next() == Some("TABLE"),
            "DROP" => rest.next().is_some_and(|kind| KINDS.contains(&kind)),
            _ => false,
        }
    })
}

fn check_no_ddl(root: &Path, crate_dir: &Path, problems: &mut Vec<String>) {
    let mut files = Vec::new();
    collect_rs_files(&crate_dir.join("src"), &mut files);
    for file in files
        .iter()
        .filter(|file| !is_test_file(file.strip_prefix(crate_dir).unwrap_or(file)))
    {
        let Ok(source) = fs::read_to_string(file) else {
            continue;
        };
        for (number, line) in product_lines(&source) {
            if has_ddl(line) {
                let shown = file.strip_prefix(root).unwrap_or(file);
                problems.push(format!(
                    "{}:{number}: DDL outside {STORE_CRATE}: {}",
                    shown.display(),
                    line.trim()
                ));
            }
        }
    }
}

const BALANCE_REDACTION_FORBIDDEN: [&str; 5] =
    ["Regex", "regex::", "LazyLock<Vec<(", "\"sk-", "BODY_KEYS"];

const BALANCE_DIRS: [&str; 2] = [
    "spanbay-llm-domain/src/llm/balance_state",
    "spanbay-llm-ops/src/llm/balance",
];

fn check_balance_no_redaction_patterns(root: &Path, crates_dir: &Path, problems: &mut Vec<String>) {
    for rel_dir in BALANCE_DIRS {
        let dir = crates_dir.join(rel_dir);
        let mut files = Vec::new();
        collect_rs_files(&dir, &mut files);
        for file in files
            .iter()
            .filter(|file| !is_test_file(file.strip_prefix(&dir).unwrap_or(file)))
        {
            let Ok(source) = fs::read_to_string(file) else {
                continue;
            };
            let shown = file.strip_prefix(root).unwrap_or(file);
            for (number, line) in product_lines(&source) {
                for forbidden in BALANCE_REDACTION_FORBIDDEN {
                    if line.contains(forbidden) {
                        problems.push(format!(
                            "{}:{number}: balance code must use `spanbay_base::secrets` instead of `{forbidden}`",
                            shown.display()
                        ));
                    }
                }
            }
        }
    }
}

fn check_dynamic_variable_names(root: &Path, crates_dir: &Path, problems: &mut Vec<String>) {
    let file = crates_dir.join("spanbay-model/src/variables.rs");
    let Ok(source) = fs::read_to_string(&file) else {
        return;
    };
    let shown = file.strip_prefix(root).unwrap_or(&file);
    let Some(resolver_body) = source
        .split("fn dynamic_variable(key: &str)")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
    else {
        problems.push(format!(
            "{}: missing `fn dynamic_variable(key: &str)`",
            shown.display()
        ));
        return;
    };
    let Some(list_body) = source
        .split("const DYNAMIC_VARIABLE_NAMES: &[&str] = &[")
        .nth(1)
        .and_then(|rest| rest.split("\n];\n").next())
    else {
        problems.push(format!(
            "{}: missing `const DYNAMIC_VARIABLE_NAMES`",
            shown.display()
        ));
        return;
    };
    let mut arms: Vec<&str> = resolver_body
        .match_indices("\"$")
        .filter_map(|(at, _)| {
            let rest = &resolver_body[at + 1..];
            let end = rest.find('"')?;
            let after = rest[end + 1..].trim_start();
            (after.starts_with("=>") || after.starts_with('|')).then_some(&rest[..end])
        })
        .collect();
    let mut listed: Vec<&str> = list_body
        .match_indices("\"$")
        .filter_map(|(at, _)| {
            let rest = &list_body[at + 1..];
            let end = rest.find('"')?;
            Some(&rest[..end])
        })
        .collect();
    arms.sort_unstable();
    listed.sort_unstable();
    if arms.is_empty() || arms != listed {
        problems.push(format!(
            "{}: `dynamic_variable_names()` ({listed:?}) is out of sync with `dynamic_variable` arms ({arms:?})",
            shown.display()
        ));
    }
}

pub fn check_all(root: &Path) -> Result<usize, Vec<String>> {
    let mut problems = Vec::new();
    let crates_dir = root.join("crates");
    let mut checked_crates = 0usize;
    let renames = match parse_manifest(&root.join("Cargo.toml")) {
        Ok(doc) => workspace_renames(&doc),
        Err(e) => {
            problems.push(e);
            Renames::new()
        }
    };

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
                        &renames,
                        &mut problems,
                    );
                }
                "spanbay-gpui" => {
                    check_crate_deps(&crates_dir, name, &["tauri"], &renames, &mut problems);
                }
                _ => {
                    // Core domain crates: completely UI-agnostic.
                    check_crate_deps(
                        &crates_dir,
                        name,
                        &["spanbay-desktop", "spanbay-gpui", "gpui", "tauri"],
                        &renames,
                        &mut problems,
                    );
                    if let Some((_, forbidden)) = FORBIDDEN_USE_CASE_DEPS
                        .iter()
                        .find(|(crate_name, _)| *crate_name == name)
                    {
                        check_exact_deps(&crates_dir, name, forbidden, &renames, &mut problems);
                    }
                    if let Some((_, forbidden)) = PURE_CRATE_FORBIDDEN_DEPS
                        .iter()
                        .find(|(crate_name, _)| *crate_name == name)
                    {
                        check_crate_deps(&crates_dir, name, forbidden, &renames, &mut problems);
                    }
                }
            }
            if name != STORE_CRATE {
                check_exact_deps_named(&crates_dir, name, "rusqlite", &renames, &mut problems);
                check_no_ddl(root, &path, &mut problems);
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

    check_balance_no_redaction_patterns(root, &crates_dir, &mut problems);
    check_dynamic_variable_names(root, &crates_dir, &mut problems);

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
    fn ddl_is_recognised_in_product_lines_only() {
        for ddl in [
            "CREATE TABLE t (v)",
            "create unique index i on t(v)",
            "CREATE TEMP VIEW v AS SELECT 1",
            "\"ALTER TABLE t ADD c\"",
            "DROP TRIGGER x",
        ] {
            assert!(has_ddl(ddl), "{ddl}");
        }
        for plain in [
            "SELECT * FROM t",
            "// we created the table earlier",
            "DROP the request",
            "let index = table.len();",
        ] {
            assert!(!has_ddl(plain), "{plain}");
        }
        let source = "fn a() {}\n#[cfg(test)]\nmod tests {\n    const X: &str = \"CREATE TABLE t (v)\";\n}\nfn b() {}\n";
        let kept: Vec<usize> = product_lines(source).iter().map(|(n, _)| *n).collect();
        assert_eq!(kept, [1, 6]);
        assert!(is_test_file(Path::new("crates/x/src/a/tests.rs")));
        assert!(is_test_file(Path::new("crates/x/src/a/tests/b.rs")));
        assert!(!is_test_file(Path::new("crates/x/src/a/latest.rs")));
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
use spanbay_desktop::core::{app::history_restore_many, app::RestoreOutcome};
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

    #[test]
    fn an_external_or_mid_file_test_module_exempts_nothing_after_it() {
        let external =
            "#[cfg(test)]\nmod tests;\n\nfn prod(state: &AppState) {\n    let _ = state.db();\n}\n";
        let mut problems = Vec::new();
        check_view_source(Path::new("views/a.rs"), external, &mut problems);
        assert_eq!(code_lines_before_tests(external), external.lines().count());
        assert!(
            problems.iter().any(|p| p.contains(":5:")),
            "got: {problems:?}"
        );

        let mid = "#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\nfn prod(state: &AppState) {\n    let _ = state.db();\n}\n";
        let mut problems = Vec::new();
        check_view_source(Path::new("views/b.rs"), mid, &mut problems);
        assert_eq!(code_lines_before_tests(mid), mid.lines().count());
        assert!(
            problems.iter().any(|p| p.contains(":7:")),
            "got: {problems:?}"
        );
    }

    #[test]
    fn any_tokio_path_and_db_blocking_are_blocked_but_tokio_handle_is_not() {
        let src = r#"use tokio::task::spawn as go;
use tokio::{spawn};
fn f(rt: &Runtime, cx: &App) {
    let _ = runtime(cx).tokio_handle();
    let _ = rt.state().db_blocking();
}
"#;
        let mut problems = Vec::new();
        check_view_source(Path::new("views/c.rs"), src, &mut problems);
        for line in [":1:", ":2:", ":5:"] {
            assert!(
                problems.iter().any(|p| p.contains(line)),
                "{line}: {problems:?}"
            );
        }
        assert!(
            !problems.iter().any(|p| p.contains(":4:")),
            "got: {problems:?}"
        );
    }

    #[test]
    fn renamed_dependencies_report_the_real_package() {
        let root: DocumentMut =
            "[workspace.dependencies]\nkit = { version = \"1\", package = \"objc2-app-kit\" }\n"
                .parse()
                .unwrap();
        let member: DocumentMut = "[dependencies]\nui = { version = \"1\", package = \"gpui\" }\nkit = { workspace = true }\n\n[target.'cfg(unix)'.dependencies]\nplain = \"1\"\n"
            .parse()
            .unwrap();
        let names = dep_names_in(&member, &workspace_renames(&root));
        for expected in ["ui", "gpui", "kit", "objc2-app-kit", "plain"] {
            assert!(names.iter().any(|n| n == expected), "{expected}: {names:?}");
        }
    }
}
