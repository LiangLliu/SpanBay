//! Skill texts in the model's history: a user message with attached skills reaches the
//! model with their `<skill>` blocks in front, and a compaction summary carries the skills its
//! range used, so they are attached again after it.
//!
//! The texts a message is sent with are kept under their SHA-256 (`agent::skill_snapshots`) and
//! named in the message's `meta.skill_snapshots`, so later steps and runs resend the same bytes
//! however the skill's file changes and the provider's prompt cache keeps hitting. A message
//! without a usable snapshot (an older message, a removed or tampered copy, a state without a
//! data folder) reads the skill's file as it is now.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use spanbay_agent::agent::skill_snapshots::{SNAPSHOT_DIR, read_snapshot, write_snapshot};
use spanbay_agent::agent::skills::{SkillBody, SkillInfo, render_skill_blocks, skill_bodies};
use spanbay_app_state::AppState;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::{AgentMessage, AgentRole, AgentSession, SkillSnapshotRef};

/// The skills one history message used (attached ones and those `read_skill` loaded) and the
/// snapshots of the attached ones.
pub(super) type UsedSkills = (String, Vec<String>, Vec<SkillSnapshotRef>);

/// `<data dir>/skill-snapshots`, or `None` for a state without a data folder.
pub(super) fn snapshot_root(state: &AppState) -> Option<PathBuf> {
    state.data_dirs().map(|dirs| dirs.root.join(SNAPSHOT_DIR))
}

/// Stores the texts of the attached skills `names` among `available` as they are now (cut to
/// the inline limit, as the model reads them) and returns their snapshots; a skill that cannot
/// be read or stored gets none and is read from its file later. Blocking.
pub(super) fn snapshot_skills(
    root: Option<&Path>,
    available: &[SkillInfo],
    names: &[String],
) -> Vec<SkillSnapshotRef> {
    let Some(root) = root.filter(|_| !names.is_empty()) else {
        return Vec::new();
    };
    skill_bodies(available, names)
        .into_iter()
        .filter_map(|(name, body)| {
            let text = body.ok()?;
            match write_snapshot(root, &text) {
                Ok(sha256) => Some(SkillSnapshotRef { name, sha256 }),
                Err(error) => {
                    log_line(
                        LogLevel::Warn,
                        "agent.skills",
                        &format!("could not keep the text of skill {name}: {error}"),
                    );
                    None
                }
            }
        })
        .collect()
}

/// [`snapshot_skills`] for a message about to be stored in `session`, with the chat's enabled
/// skills. Blocking.
pub(super) fn snapshot_for_session(
    state: &AppState,
    session: &AgentSession,
    names: &[String],
) -> Vec<SkillSnapshotRef> {
    if names.is_empty() {
        return Vec::new();
    }
    let available = super::resolve::chat_skills(
        state,
        &state.settings(),
        session.workspace_dir.as_deref().map(Path::new),
        &session.disabled_skills,
    );
    snapshot_skills(snapshot_root(state).as_deref(), &available, names)
}

/// The texts of `names` (deduplicated, in order): from their snapshot when it reads back, else
/// from the skill's file now.
fn bodies(
    root: Option<&Path>,
    available: &[SkillInfo],
    names: &[String],
    snapshots: &[SkillSnapshotRef],
) -> Vec<SkillBody> {
    let mut seen = HashSet::new();
    names
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .flat_map(|name| {
            let kept = root.and_then(|root| {
                snapshots
                    .iter()
                    .find(|snapshot| &snapshot.name == name)
                    .and_then(|snapshot| read_snapshot(root, &snapshot.sha256))
            });
            match kept {
                Some(text) => vec![(name.clone(), Ok(text))],
                None => skill_bodies(available, std::slice::from_ref(name)),
            }
        })
        .collect()
}

fn read_skill_names(parts: &[HubPart]) -> impl Iterator<Item = String> + '_ {
    parts.iter().filter_map(|part| match part {
        HubPart::ToolCall {
            name, arguments, ..
        } if name == "read_skill" => serde_json::from_str::<Value>(arguments)
            .ok()?
            .get("name")?
            .as_str()
            .map(str::to_owned),
        _ => None,
    })
}

/// Adds the skill blocks to the user messages and summaries of `messages` that name skills, and
/// returns the skills each message used, in order. Blocking (reads snapshots and `SKILL.md`
/// files).
pub(super) fn attach_skills(
    messages: &mut [AgentMessage],
    available: &[SkillInfo],
    root: Option<&Path>,
) -> Vec<UsedSkills> {
    messages
        .iter_mut()
        .map(|message| {
            let attached = message.meta.skills.clone();
            let snapshots = message.meta.skill_snapshots.clone();
            if !attached.is_empty() && matches!(message.role, AgentRole::User | AgentRole::Summary)
            {
                let (blocks, _) =
                    render_skill_blocks(&bodies(root, available, &attached, &snapshots));
                let part = HubPart::text(blocks);
                if message.role == AgentRole::User {
                    message.parts.insert(0, part);
                } else {
                    message.parts.push(part);
                }
            }
            let mut used = attached;
            for name in read_skill_names(&message.parts) {
                if !used.contains(&name) {
                    used.push(name);
                }
            }
            (message.id.clone(), used, snapshots)
        })
        .collect()
}

/// The skills used by the messages up to and including `through`, each once, with the newest
/// snapshot of each: what a summary replacing them attaches again.
pub(super) fn used_through(
    used: &[UsedSkills],
    through: &str,
) -> (Vec<String>, Vec<SkillSnapshotRef>) {
    let end = used
        .iter()
        .position(|(id, _, _)| id == through)
        .map_or(0, |index| index + 1);
    let mut names = Vec::new();
    let mut snapshots: Vec<SkillSnapshotRef> = Vec::new();
    for (_, used_names, used_snapshots) in &used[..end] {
        for name in used_names {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        for snapshot in used_snapshots {
            snapshots.retain(|kept| kept.name != snapshot.name);
            snapshots.push(snapshot.clone());
        }
    }
    (names, snapshots)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use spanbay_agent::agent::skills::discover_skills;

    use super::*;

    fn skill_dir(root: &Path, body: &str) -> Vec<SkillInfo> {
        let dir = root.join("skills").join("deploy");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: deploy\ndescription: Ship it\n---\n{body}"),
        )
        .unwrap();
        discover_skills(&[root.join("skills")], &["user".to_owned()])
    }

    fn user_message(snapshots: Vec<SkillSnapshotRef>) -> AgentMessage {
        let mut message = AgentMessage {
            id: "am_1".to_owned(),
            session_id: "as_1".to_owned(),
            seq: 1,
            role: AgentRole::User,
            parts: vec![HubPart::text("go")],
            usage: None,
            model: None,
            error: None,
            created_at_ms: 0,
            run_id: None,
            cost_micro_usd: 0,
            cost_currency: None,
            partial: false,
            meta: spanbay_model::agent::AgentMessageMeta::default(),
            attachments: Vec::new(),
        };
        message.meta.skills = vec!["deploy".to_owned()];
        message.meta.skill_snapshots = snapshots;
        message
    }

    fn rendered(message: &AgentMessage, available: &[SkillInfo], root: Option<&Path>) -> String {
        let mut messages = vec![message.clone()];
        attach_skills(&mut messages, available, root);
        spanbay_llm::llm::hub::text_of(&messages[0].parts[..1])
    }

    #[test]
    fn a_sent_message_keeps_its_skill_text_after_the_file_changes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(SNAPSHOT_DIR);
        let available = skill_dir(temp.path(), "Step one.");
        let snapshots = snapshot_skills(Some(&root), &available, &["deploy".to_owned()]);
        assert_eq!(snapshots.len(), 1);
        let message = user_message(snapshots);
        let before = rendered(&message, &available, Some(&root));
        assert!(before.contains("Step one."), "{before}");

        let changed = skill_dir(temp.path(), "Step two.");
        // The sent message reads the same bytes; a message without a snapshot reads the file.
        assert_eq!(rendered(&message, &changed, Some(&root)), before);
        let legacy = user_message(Vec::new());
        assert!(rendered(&legacy, &changed, Some(&root)).contains("Step two."));

        // A removed snapshot falls back to the file as it is now.
        fs::remove_dir_all(&root).unwrap();
        assert!(rendered(&message, &changed, Some(&root)).contains("Step two."));
    }

    #[test]
    fn a_malformed_snapshot_hash_falls_back_without_reading_outside_the_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(SNAPSHOT_DIR);
        fs::create_dir_all(&root).unwrap();
        fs::write(temp.path().join("outside"), "stolen text").unwrap();
        let available = skill_dir(temp.path(), "From the file.");
        let message = user_message(vec![SkillSnapshotRef {
            name: "deploy".to_owned(),
            sha256: "../outside".to_owned(),
        }]);
        let text = rendered(&message, &available, Some(&root));
        assert!(
            text.contains("From the file.") && !text.contains("stolen"),
            "{text}"
        );
    }

    #[test]
    fn a_summary_carries_the_newest_snapshot_of_each_skill() {
        let snapshot = |sha: &str| SkillSnapshotRef {
            name: "deploy".to_owned(),
            sha256: sha.to_owned(),
        };
        let used = vec![
            (
                "a".to_owned(),
                vec!["deploy".to_owned()],
                vec![snapshot("1")],
            ),
            (
                "b".to_owned(),
                vec!["deploy".to_owned(), "lint".to_owned()],
                vec![snapshot("2")],
            ),
            ("c".to_owned(), vec!["late".to_owned()], Vec::new()),
        ];
        let (names, snapshots) = used_through(&used, "b");
        assert_eq!(names, ["deploy", "lint"]);
        assert_eq!(snapshots, [snapshot("2")]);
    }
}
