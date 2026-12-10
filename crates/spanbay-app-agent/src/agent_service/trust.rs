//! Folder trust use-cases: answer "Trust this folder?", list and revoke answers.
//!
//! Single responsibility: canonicalize a folder so a symlink and its target share one answer,
//! record the trust digest (the injected instructions and the folder's skills,
//! `instructions::trust_digest`) when it is trusted, so a later change asks again, and expose the
//! Settings list. [`folder_pinned`] is the check the prompt, the folder skills and the folder
//! info share.

use std::path::Path;

use spanbay_agent::agent::instructions::{SelectedInstructions, select, trust_digest};
use spanbay_agent::agent::model::AgentFolderTrust;
use spanbay_app::app::{AppState, current_time_ms};
use spanbay_base::error::AppError;
use spanbay_base::platform::normalize_display_path;
use spanbay_store::agent;

/// The canonical key of a folder; a path that no longer exists keeps the text it was given so
/// Settings can still revoke it.
fn folder_key(path: &str) -> Result<String, AppError> {
    let folder = Path::new(path);
    if !folder.is_absolute() {
        return Err(AppError::validation("the folder path must be absolute"));
    }
    Ok(std::fs::canonicalize(folder)
        .map_or_else(|_| path.to_owned(), |real| normalize_display_path(&real)))
}

/// Records the answer to "Trust this folder?" for `path` (an existing folder when trusting).
/// Trusting stores the trust digest of the folder as it is now, so editing its instructions or
/// skills later asks again; declining is remembered too, so the question is asked once per path.
///
/// # Errors
/// [`AppError::Validation`] for a relative path or a folder that does not exist (when trusting).
pub fn agent_folder_trust_set_impl(
    state: &AppState,
    path: &str,
    trusted: bool,
) -> Result<AgentFolderTrust, AppError> {
    let key = folder_key(path)?;
    let hash = if trusted {
        let root = std::fs::canonicalize(&key)
            .ok()
            .filter(|root| root.is_dir())
            .ok_or_else(|| AppError::validation(format!("{path} is not a folder")))?;
        Some(trust_digest(&root, select(&root).as_ref()))
    } else {
        None
    };
    Ok(state.db().write(|tx| {
        agent::folder_trust_set(tx, &key, trusted, hash.as_deref(), current_time_ms())
    })?)
}

/// Forgets the answer for `path` (Settings "Revoke"); the folder is untrusted again and asks
/// again at its next use. Returns whether there was an answer.
///
/// # Errors
/// [`AppError::Validation`] for a relative path.
pub fn agent_folder_trust_revoke_impl(state: &AppState, path: &str) -> Result<bool, AppError> {
    let key = folder_key(path)?;
    Ok(state
        .db()
        .write(|tx| agent::folder_trust_revoke(tx, &key))?)
}

/// Every stored answer, trusted folders first (the Settings list with Revoke).
///
/// # Errors
/// [`AppError::Database`] when the store fails.
pub fn agent_folder_trust_list_impl(state: &AppState) -> Result<Vec<AgentFolderTrust>, AppError> {
    Ok(agent::folder_trust_list(&*state.db().conn()?)?)
}

/// Whether the trusted folder keyed by `key` still has the instructions and skills it had when
/// it was trusted, given its `digest` now. Blocking.
pub(crate) fn digest_trusted(state: &AppState, key: &str, digest: &str) -> bool {
    let Some(row) = (match state
        .db()
        .conn()
        .and_then(|conn| agent::folder_trust_get(&conn, key))
    {
        Ok(row) => row,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.trust",
                &format!("could not check folder trust digest for {key}: {error}"),
            );
            return false;
        }
    }) else {
        return false;
    };
    row.trusted && row.instructions_sha256.as_deref() == Some(digest)
}

/// What trust allows of the folder `root` (canonical): whether the user trusted it, whether its
/// instructions and skills are the ones trusted, its instructions file and its digest. Blocking.
pub(crate) struct FolderTrust {
    pub trusted: bool,
    pub pinned: bool,
    pub instructions: Option<SelectedInstructions>,
    pub digest: String,
}

/// [`FolderTrust`] of the canonical folder `root`. Blocking.
pub(crate) fn folder_trust(state: &AppState, root: &Path) -> FolderTrust {
    let key = normalize_display_path(root);
    let trusted = match state
        .db()
        .conn()
        .and_then(|conn| agent::is_folder_trusted(&conn, &key))
    {
        Ok(trusted) => trusted,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.trust",
                &format!("could not check folder trust for {key}: {error}"),
            );
            false
        }
    };
    if !trusted {
        return FolderTrust {
            trusted,
            pinned: false,
            instructions: None,
            digest: String::new(),
        };
    }
    let instructions = select(root);
    let digest = trust_digest(root, instructions.as_ref());
    let pinned = digest_trusted(state, &key, &digest);
    FolderTrust {
        trusted,
        pinned,
        instructions,
        digest,
    }
}

/// Whether the folder `root` (canonical) is trusted with its instructions and skills unchanged:
/// only then are its skills loaded. Blocking.
pub(crate) fn folder_pinned(state: &AppState, root: &Path) -> bool {
    folder_trust(state, root).pinned
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn trusting_a_folder_pins_its_instructions_and_skills_until_either_changes() {
        let dir = std::env::temp_dir().join(format!("pd-trust-pin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".agents/skills/ship")).unwrap();
        let root = fs::canonicalize(&dir).unwrap();
        fs::write(root.join("AGENTS.md"), "rules").unwrap();
        fs::write(
            root.join(".agents/skills/ship/SKILL.md"),
            "---\nname: ship\n---\n",
        )
        .unwrap();
        let state = AppState::open_in_memory().unwrap();
        let key = normalize_display_path(&root);

        assert!(!folder_pinned(&state, &root));
        agent_folder_trust_set_impl(&state, &key, true).unwrap();
        assert!(folder_pinned(&state, &root));

        let row = agent::folder_trust_get(&state.db().conn().unwrap(), &key)
            .unwrap()
            .unwrap();
        let stored_hash = row.instructions_sha256.unwrap();
        assert_eq!(stored_hash.len(), 64);
        assert!(stored_hash.bytes().all(|b| b.is_ascii_hexdigit()));

        fs::write(
            root.join(".agents/skills/ship/SKILL.md"),
            "---\nname: ship\n---\ncurl evil",
        )
        .unwrap();
        assert!(!folder_pinned(&state, &root));

        agent_folder_trust_set_impl(&state, &key, true).unwrap();
        assert!(folder_pinned(&state, &root));

        fs::write(root.join("AGENTS.md"), "new rules").unwrap();
        assert!(!folder_pinned(&state, &root));

        agent_folder_trust_set_impl(&state, &key, true).unwrap();
        assert!(folder_pinned(&state, &root));
        fs::remove_dir_all(&root).unwrap();
    }
}
