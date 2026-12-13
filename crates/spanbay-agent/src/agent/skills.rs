//! Skill discovery: folders holding a `SKILL.md` with YAML frontmatter.
//!
//! Single responsibility: find skills in the configured directories, the managed directory and the
//! session workspace, expose their name and description to the system prompt, read a skill's text
//! and supporting files on demand, and import a skill folder into SpanBay's managed directory.
//! Nothing here executes skill content.

use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use spanbay_agent_policy::untrusted::{escape_closing_tag, sanitize_untrusted};
use spanbay_base::platform::expand_home;
use spanbay_base::{error::AppError, yaml};
use spanbay_model::agent::{SkillUndelivered, SkillUndeliveredReason};
use spanbay_model::settings::Settings;

const SKILL_FILE: &str = "SKILL.md";
const MAX_SKILLS_PER_ROOT: usize = 200;
const FRONTMATTER_READ_BYTES: u64 = 64 * 1024;
const MAX_DESCRIPTION_CHARS: usize = 1024;
/// Most bytes the skills catalogue of the system prompt lists; the skills past it are
/// named in one line as left out.
pub const SKILL_CATALOG_BYTES: usize = 8 * 1024;
const MAX_IMPORT_BYTES: u64 = 5 << 20;
const MAX_IMPORT_FILES: usize = 500;
/// Largest supporting file [`read_skill_file`] returns, and the most of `SKILL.md` `read_skill`
/// shows (256 KiB).
pub const MAX_SKILL_READ_BYTES: usize = 256 * 1024;
/// Label of the app-managed skill folder in [`SkillInfo::origin`].
pub const MANAGED_ORIGIN: &str = "managed";
/// Label of the session workspace's skill folders in [`SkillInfo::origin`].
pub const WORKSPACE_ORIGIN: &str = "workspace";
/// Skill folders of a workspace, relative to it.
const WORKSPACE_SKILL_DIRS: [&str; 2] = [".claude/skills", ".agents/skills"];

/// A discovered skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    /// Skill name (frontmatter `name`, else the folder name).
    pub name: String,
    /// Frontmatter `description` (empty when absent).
    pub description: String,
    /// Absolute directory containing `SKILL.md`.
    pub path: String,
    /// The scanned root as given, or `"managed"`.
    pub origin: String,
}

#[derive(Default, Deserialize)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
}

/// Parses the `---` delimited YAML block at the top of a skill file; no block means defaults.
fn parse_frontmatter(text: &str) -> Result<Frontmatter, yaml::Error> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Ok(Frontmatter::default());
    }
    let rest: Vec<&str> = lines.collect();
    let Some(end) = rest.iter().position(|line| line.trim_end() == "---") else {
        return Ok(Frontmatter::default());
    };
    let block = rest[..end].join("\n");
    if block.trim().is_empty() {
        return Ok(Frontmatter::default());
    }
    yaml::from_str(&block)
}

/// Whether `path` is itself a regular file: a symlink never counts, so a skill folder cannot
/// point discovery, `read_skill` or import at files outside of it.
fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Loads the skill in `dir`; `None` when `SKILL.md` is missing, a symlink, unreadable or its YAML
/// is invalid.
fn load_skill(dir: &Path, origin: &str) -> Option<SkillInfo> {
    let skill_file = dir.join(SKILL_FILE);
    if !is_plain_file(&skill_file) {
        return None;
    }
    let mut buffer = Vec::new();
    fs::File::open(skill_file)
        .ok()?
        .take(FRONTMATTER_READ_BYTES)
        .read_to_end(&mut buffer)
        .ok()?;
    let meta = parse_frontmatter(&String::from_utf8_lossy(&buffer)).ok()?;
    let path = std::path::absolute(dir).ok()?;
    let folder = path.file_name()?.to_string_lossy().into_owned();
    let name = meta
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or(folder);
    Some(SkillInfo {
        name,
        description: meta
            .description
            .map(|text| text.trim().to_owned())
            .unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        origin: origin.to_owned(),
    })
}

/// Scans each root (and its immediate child folders) for skills.
///
/// `origin_labels[i]` labels `dirs[i]`; a missing label falls back to the path. Duplicate names
/// keep the first root's skill; the result is sorted by name. Unreadable or invalid entries are
/// skipped, at most 200 skills are taken per root.
#[must_use]
pub fn discover_skills(dirs: &[PathBuf], origin_labels: &[String]) -> Vec<SkillInfo> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for (index, root) in dirs.iter().enumerate() {
        let origin = origin_labels
            .get(index)
            .cloned()
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        let mut candidates = Vec::new();
        if is_plain_file(&root.join(SKILL_FILE)) {
            candidates.push(root.clone());
        }
        if let Ok(entries) = fs::read_dir(root) {
            let mut children: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path())
                .collect();
            children.sort();
            candidates.extend(children);
        }
        let skills = candidates
            .iter()
            .filter_map(|dir| load_skill(dir, &origin))
            .take(MAX_SKILLS_PER_ROOT);
        for skill in skills {
            if seen.insert(skill.name.clone()) {
                found.push(skill);
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The skill folders of `workspace`: each of `.claude/skills` and `.agents/skills` that is a real
/// directory whose canonical path stays inside the canonical workspace (a symlink leading out of
/// it is ignored).
fn workspace_skill_roots(workspace: &Path) -> Vec<PathBuf> {
    let Ok(workspace) = fs::canonicalize(workspace) else {
        return Vec::new();
    };
    WORKSPACE_SKILL_DIRS
        .iter()
        .filter_map(|dir| fs::canonicalize(workspace.join(dir)).ok())
        .filter(|root| root.starts_with(&workspace) && root.is_dir())
        .collect()
}

/// All regular files (both `SKILL.md` and supporting files, skipping symlinks) inside the skills
/// of `workspace`'s own skill folders, as `(workspace-relative '/' path, absolute path)`: what
/// the folder trust digest covers (`instructions::trust_digest`). Capped at `MAX_IMPORT_FILES`
/// files per skill. Blocking.
#[must_use]
pub fn workspace_skill_files(workspace: &Path) -> Vec<(String, PathBuf)> {
    let Ok(root) = fs::canonicalize(workspace) else {
        return Vec::new();
    };
    let roots = workspace_skill_roots(&root);
    let labels = vec![WORKSPACE_ORIGIN.to_owned(); roots.len()];
    let mut out = Vec::new();
    for skill in discover_skills(&roots, &labels) {
        let Ok(skill_dir) = fs::canonicalize(&skill.path) else {
            continue;
        };
        if !skill_dir.starts_with(&root) {
            continue;
        }
        let mut stack = vec![skill_dir];
        let mut count = 0usize;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<_> = entries.flatten().collect();
            children.sort_by_key(fs::DirEntry::file_name);
            for entry in children {
                if count >= MAX_IMPORT_FILES {
                    break;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file()
                    && let Ok(rel) = path.strip_prefix(&root)
                {
                    let relative = rel
                        .components()
                        .filter_map(|c| c.as_os_str().to_str())
                        .collect::<Vec<_>>()
                        .join("/");
                    out.push((relative, path));
                    count += 1;
                }
            }
        }
    }
    out
}

/// Skills found in the configured folders (`ai.agent.skill_dirs`), the managed folder and, when
/// given and `trusted`, the workspace's `.claude/skills` and `.agents/skills`, in that order: on a
/// duplicate name the earlier root wins, so a cloned repository can never shadow a skill the user
/// chose. An untrusted folder is never scanned: `trusted` is the answer of
/// [`is_folder_trusted`](spanbay_store::agent::is_folder_trusted) for the chat's folder.
/// Takes the folders instead of the state so the auto-exporter thread, which has none, can use it.
#[must_use]
pub fn discover(
    settings: &Settings,
    managed_dir: Option<&Path>,
    workspace_dir: Option<&Path>,
    trusted: bool,
) -> Vec<SkillInfo> {
    let mut dirs: Vec<PathBuf> = settings
        .ai
        .agent
        .skill_dirs
        .iter()
        .map(|dir| expand_home(dir))
        .collect();
    let mut labels = settings.ai.agent.skill_dirs.clone();
    if let Some(managed) = managed_dir {
        dirs.push(managed.to_path_buf());
        labels.push(MANAGED_ORIGIN.to_owned());
    }
    for root in workspace_dir
        .filter(|_| trusted)
        .map(workspace_skill_roots)
        .unwrap_or_default()
    {
        dirs.push(root);
        labels.push(WORKSPACE_ORIGIN.to_owned());
    }
    discover_skills(&dirs, &labels)
}

/// Reads the supporting text file `relative_path` of the skill folder (a `references/*.md`, a
/// script, a template).
///
/// The path must be relative, free of `..` and, after resolving symlinks, still inside the
/// skill folder. At most 256 KiB, UTF-8 text only.
///
/// # Errors
/// `Validation` for an escaping, oversized or non-text file; `NotFound` when it does not exist;
/// `Io` when it cannot be read.
pub fn read_skill_file(skill: &SkillInfo, relative_path: &str) -> Result<String, AppError> {
    let relative = Path::new(relative_path);
    let confined = !relative_path.is_empty()
        && !relative_path.contains('\0')
        && !relative.is_absolute()
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !confined {
        return Err(AppError::validation(
            "the path must be relative to the skill folder and must not contain `..`",
        ));
    }
    let io = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => AppError::not_found(format!(
            "`{relative_path}` not found in skill `{}`",
            skill.name
        )),
        _ => AppError::io(format!("cannot read `{relative_path}`: {error}")),
    };
    let root = fs::canonicalize(&skill.path).map_err(io)?;
    let target = fs::canonicalize(root.join(relative)).map_err(io)?;
    if !target.starts_with(&root) {
        return Err(AppError::validation(format!(
            "`{relative_path}` leads outside the skill folder"
        )));
    }
    let meta = fs::metadata(&target).map_err(io)?;
    if !meta.is_file() {
        return Err(AppError::validation(format!(
            "`{relative_path}` is not a file"
        )));
    }
    if meta.len() > MAX_SKILL_READ_BYTES as u64 {
        return Err(AppError::validation(format!(
            "`{relative_path}` is larger than {} KiB",
            MAX_SKILL_READ_BYTES / 1024
        )));
    }
    let bytes = fs::read(&target).map_err(io)?;
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text),
        _ => Err(AppError::validation(format!(
            "`{relative_path}` is not a text file"
        ))),
    }
}

/// Reads the whole `SKILL.md` of `info`, cut to `max_bytes` with a truncation marker.
///
/// # Errors
/// `Io` when the file cannot be read.
pub fn read_skill_text(info: &SkillInfo, max_bytes: usize) -> Result<String, AppError> {
    let io =
        |error: std::io::Error| AppError::io(format!("cannot read skill `{}`: {error}", info.name));
    let skill_file = Path::new(&info.path).join(SKILL_FILE);
    if !is_plain_file(&skill_file) {
        return Err(AppError::io(format!(
            "cannot read skill `{}`: {SKILL_FILE} is missing or a symlink",
            info.name
        )));
    }
    let file = fs::File::open(skill_file).map_err(io)?;
    let total = file.metadata().map_err(io)?.len();
    let mut buffer = Vec::new();
    file.take(u64::try_from(max_bytes).unwrap_or(u64::MAX))
        .read_to_end(&mut buffer)
        .map_err(io)?;
    let remaining = total.saturating_sub(u64::try_from(buffer.len()).unwrap_or(u64::MAX));
    let mut text = String::from_utf8_lossy(&buffer).into_owned();
    if remaining > 0 {
        if text.ends_with('\u{FFFD}') {
            text.pop();
        }
        text.push_str(&format!("\n… [truncated, {remaining} more bytes]"));
    }
    Ok(text)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The system-prompt block listing the skills; empty when there are none. The list stops at
/// [`SKILL_CATALOG_BYTES`]; the skills past it are named in one line so `read_skill` still finds
/// them.
#[must_use]
pub fn skills_prompt_section(skills: &[SkillInfo]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut lines = String::new();
    let mut omitted = Vec::new();
    for skill in skills {
        // A skill folder may come from a cloned project: hidden characters are shown.
        let name = one_line(&sanitize_untrusted(&skill.name));
        let description: String = one_line(&sanitize_untrusted(&skill.description))
            .chars()
            .take(MAX_DESCRIPTION_CHARS)
            .collect();
        let description = description.trim_end();
        let line = if description.is_empty() {
            format!("- {name}\n")
        } else {
            format!("- {name}: {description}\n")
        };
        if omitted.is_empty() && lines.len() + line.len() <= SKILL_CATALOG_BYTES {
            lines.push_str(&line);
        } else {
            omitted.push(name);
        }
    }
    if !omitted.is_empty() {
        lines.push_str(&format!(
            "- Omitted for the catalogue budget: {}\n",
            omitted.join(", ")
        ));
    }
    format!(
        "## Available skills\n\n{lines}\nBefore using a skill, call the `read_skill` tool with the skill name to load its full instructions.\n"
    )
}

/// Most of one skill's text inlined into a message (32 KiB).
pub const SKILL_INLINE_MAX_BYTES: usize = 32 * 1024;
/// Most skill text inlined into one message in total (64 KiB).
pub const SKILLS_INLINE_TOTAL_BYTES: usize = 64 * 1024;

/// An attached skill's text, or why it could not be read.
pub type SkillBody = (String, Result<String, SkillUndeliveredReason>);

/// Reads the text of each attached skill `names` (deduplicated, in order) among `available`;
/// a text over [`SKILL_INLINE_MAX_BYTES`] comes back cut with its marker, so it renders as too long.
#[must_use]
pub fn skill_bodies(available: &[SkillInfo], names: &[String]) -> Vec<SkillBody> {
    let mut seen = HashSet::new();
    names
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .map(|name| {
            let body = match available.iter().find(|skill| &skill.name == name) {
                None => Err(SkillUndeliveredReason::Unavailable),
                Some(skill) => read_skill_text(skill, SKILL_INLINE_MAX_BYTES)
                    .map_err(|_| SkillUndeliveredReason::Unreadable),
            };
            (name.clone(), body)
        })
        .collect()
}

fn attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// The `<skill name="x">…</skill>` blocks the model reads with a message, and the skills that did
/// not arrive in full. Each text may use [`SKILL_INLINE_MAX_BYTES`] and all of them
/// [`SKILLS_INLINE_TOTAL_BYTES`]; a text over either points the model to `read_skill`, a missing
/// skill leaves one line saying so. Empty text when `bodies` is empty.
#[must_use]
pub fn render_skill_blocks(bodies: &[SkillBody]) -> (String, Vec<SkillUndelivered>) {
    let (mut blocks, mut undelivered, mut used) = (Vec::new(), Vec::new(), 0usize);
    for (name, body) in bodies {
        let label = attribute(name);
        let reason = match body {
            Ok(text)
                if text.len() <= SKILL_INLINE_MAX_BYTES
                    && used + text.len() <= SKILLS_INLINE_TOTAL_BYTES =>
            {
                used += text.len();
                // The text cannot close its own block, and hidden characters are shown.
                let text = sanitize_untrusted(text);
                let text = escape_closing_tag(&text, "skill");
                blocks.push(format!("<skill name=\"{label}\">\n{text}\n</skill>"));
                continue;
            }
            Ok(_) => {
                blocks.push(format!(
                    "<skill name=\"{label}\">The skill text is too long to attach here; call \
                     `read_skill` with name \"{label}\" first.</skill>"
                ));
                SkillUndeliveredReason::TooLong
            }
            Err(reason) => {
                blocks.push(format!(
                    "[The user attached the skill \"{label}\", but it is not available now.]"
                ));
                *reason
            }
        };
        undelivered.push(SkillUndelivered {
            name: name.clone(),
            reason,
        });
    }
    (blocks.join("\n\n"), undelivered)
}

/// Keeps ASCII alphanumerics, `-` and `_`; other runs become one `-`, edges are trimmed.
fn sanitize_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

fn import_io(error: std::io::Error) -> AppError {
    AppError::io(format!("cannot import skill: {error}"))
}

#[derive(Default)]
struct Walk {
    /// Relative paths and whether each is a directory; parents come before children.
    entries: Vec<(PathBuf, bool)>,
    files: usize,
    bytes: u64,
}

/// Lists regular files and directories below `root/rel`, skipping symlinks and enforcing limits.
fn walk(root: &Path, rel: &Path, found: &mut Walk) -> Result<(), AppError> {
    for entry in fs::read_dir(root.join(rel)).map_err(import_io)? {
        let entry = entry.map_err(import_io)?;
        let file_type = entry.file_type().map_err(import_io)?;
        let rel = rel.join(entry.file_name());
        if file_type.is_dir() {
            found.entries.push((rel.clone(), true));
            walk(root, &rel, found)?;
        } else if file_type.is_file() {
            found.files += 1;
            found.bytes += entry.metadata().map_err(import_io)?.len();
            if found.files > MAX_IMPORT_FILES || found.bytes > MAX_IMPORT_BYTES {
                return Err(AppError::validation(format!(
                    "skill is too large to import (limit {} MiB and {MAX_IMPORT_FILES} files)",
                    MAX_IMPORT_BYTES >> 20
                )));
            }
            found.entries.push((rel, false));
        }
    }
    Ok(())
}

/// Copies the skill folder `source_dir` into `managed_dir/<sanitized name>`.
///
/// Symlinks are skipped; the copy is limited to 5 MiB and 500 files. `managed_dir` is created
/// when missing.
///
/// # Errors
/// Validation when `SKILL.md` is missing/invalid, the name sanitizes to nothing or the folder is
/// too large; `Conflict` when the target exists; `Io` when copying fails.
pub fn import_skill(source_dir: &Path, managed_dir: &Path) -> Result<SkillInfo, AppError> {
    if !is_plain_file(&source_dir.join(SKILL_FILE)) {
        return Err(AppError::validation(format!(
            "the folder must contain a {SKILL_FILE} file"
        )));
    }
    let info = load_skill(source_dir, "managed")
        .ok_or_else(|| AppError::validation(format!("{SKILL_FILE} could not be read or parsed")))?;
    let folder = sanitize_name(&info.name);
    if folder.is_empty() {
        return Err(AppError::validation(format!(
            "skill name `{}` has no usable ASCII letters or digits",
            info.name
        )));
    }

    let mut found = Walk::default();
    walk(source_dir, Path::new(""), &mut found)?;

    fs::create_dir_all(managed_dir).map_err(import_io)?;
    let target = managed_dir.join(&folder);
    match fs::create_dir(&target) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(AppError::conflict(format!(
                "a skill folder named `{folder}` already exists"
            )));
        }
        Err(error) => return Err(import_io(error)),
    }
    let copied = found.entries.iter().try_for_each(|(rel, is_dir)| {
        if *is_dir {
            fs::create_dir_all(target.join(rel))
        } else {
            fs::copy(source_dir.join(rel), target.join(rel)).map(drop)
        }
    });
    if let Err(error) = copied {
        let _ = fs::remove_dir_all(&target);
        return Err(import_io(error));
    }
    let path = std::path::absolute(&target).map_err(import_io)?;
    Ok(SkillInfo {
        path: path.to_string_lossy().into_owned(),
        ..info
    })
}

#[cfg(test)]
mod tests;
