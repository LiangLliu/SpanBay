//! What a resumed run does first with the calls its interrupted run left without a result
//! (D-407, D-408).
//!
//! A tool turn is stored with a placeholder result per call (`[interrupted before tool
//! finished]`); the pipeline replaces each when the call ends. A call whose placeholder survived
//! a restart is decided here from what the store says about it, before the resumed run's first
//! model call: a call that never started, a read, or one the user answers on a kept gate runs
//! through the per-call pipeline (planned again under the permissions in force now); a file
//! change is read back from the file-change journal; anything else that started may have taken
//! effect and is never run again on its own. Pure: the app layer gathers the facts.

use spanbay_base::crypto::sha256_hex;
use spanbay_model::agent::ToolCallStatus;
use spanbay_model::agent::board::ChangedFileKind;
use spanbay_model::agent::resume::{PendingGateStatus, ReplayClass};

use super::runner::ToolCall;

/// What a resumed run reads for a call that may have taken effect.
pub const UNKNOWN_RESULT: &str = "Result unknown: the app stopped while this call ran, so it may have taken effect. Do not repeat it without checking the current state first, or ask the user.";
/// Audit `decided_by` written when a resumed run settles a call as [`ResumeAction::Unknown`],
/// so later resumes in the same chain keep repeat-ask protection even after the placeholder is gone.
pub const RESTART_UNKNOWN_DECIDER: &str = "restart:unknown";

/// What the store says about one call left with its placeholder.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingCall {
    pub call: ToolCall,
    /// Its audit row says it started (the mark written before the tool ran).
    pub started: bool,
    /// The class it started under; `None` when it never started.
    pub replay: Option<ReplayClass>,
    /// The kept gate that asked the user about it, if any.
    pub gate: Option<PendingGateStatus>,
    /// The file changes the journal holds for it (a journaled call).
    pub journal: Vec<JournalEntry>,
    /// The sub-agent a `task` call started, when it has one.
    pub child: Option<PendingChild>,
}

/// What the store says about the sub-agent a `task` call started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingChild {
    /// Interrupted and resumable: carry it on in `session_id`.
    Resumable { session_id: String },
    /// Already finished (completed, stopped, failed or unresumable): reuse its stored report
    /// instead of starting it again.
    Finished {
        status: ToolCallStatus,
        text: String,
        external: bool,
        cap: Option<usize>,
    },
}

/// One file change the journal holds for a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub path: String,
    pub kind: ChangedFileKind,
    pub added: u32,
    pub removed: u32,
}

/// What a resumed run does with a call before its first model call.
#[derive(Debug, Clone, PartialEq)]
pub enum ResumeAction {
    /// The call started and may have taken effect: settle with [`UNKNOWN_RESULT`] and force an
    /// ask if the model repeats it.
    Unknown,
    /// Store this result for the call without running it.
    Settle {
        status: ToolCallStatus,
        text: String,
        external: bool,
        cap: Option<usize>,
    },
    /// Run the call through the per-call pipeline, with these arguments.
    Run { arguments: String },
}

/// The calls of the interrupted run's last tool turn, decided.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeIntro {
    /// The assistant message that made the calls.
    pub assistant_id: String,
    /// The tool message holding their results.
    pub tool_message_id: String,
    pub calls: Vec<(ToolCall, ResumeAction)>,
}

/// The digest of a call a kept gate asked about and a repeat is matched by: tool name and
/// arguments.
#[must_use]
pub fn call_digest(name: &str, arguments: &str) -> String {
    sha256_hex(format!("{name}\0{arguments}").as_bytes())
}

/// What a resumed run does with `pending`.
#[must_use]
pub fn decide(pending: &PendingCall) -> ResumeAction {
    let run = |arguments: String| ResumeAction::Run { arguments };
    let original = || run(pending.call.arguments.clone());
    // A live kept gate (open or answered) decides on its own: an answer given after the restart
    // is used (the host holds it by gate id), an open one is asked again.
    if pending.gate.is_some() {
        return original();
    }
    if !pending.started {
        return original();
    }
    match pending.replay {
        Some(ReplayClass::Pure | ReplayClass::Gate) => original(),
        Some(ReplayClass::Journaled) => journal_result(&pending.call, &pending.journal),
        Some(ReplayClass::Delegated) => match &pending.child {
            Some(PendingChild::Resumable { session_id }) => {
                run(with_resume(&pending.call.arguments, session_id))
            }
            Some(PendingChild::Finished {
                status,
                text,
                external,
                cap,
            }) => ResumeAction::Settle {
                status: *status,
                text: text.clone(),
                external: *external,
                cap: *cap,
            },
            None => original(),
        },
        Some(ReplayClass::SideEffect) | None => ResumeAction::Unknown,
    }
}

fn describe_entry(entry: &JournalEntry) -> String {
    match entry.kind {
        ChangedFileKind::Create => format!("created {} (+{})", entry.path, entry.added),
        ChangedFileKind::Edit => {
            format!(
                "edited {} (+{} -{})",
                entry.path, entry.added, entry.removed
            )
        }
        ChangedFileKind::Delete => format!("deleted {} (-{})", entry.path, entry.removed),
    }
}

/// The result of a journaled call read back from the journal. A `move_file` needs both its
/// create and delete legs to count as applied; a single surviving leg is reported as partial.
fn journal_result(call: &ToolCall, journal: &[JournalEntry]) -> ResumeAction {
    let settle = |status, text| ResumeAction::Settle {
        status,
        text,
        external: false,
        cap: None,
    };
    if journal.is_empty() {
        return settle(
            ToolCallStatus::Interrupted,
            "Not applied: the app stopped before this change was written; the files are unchanged."
                .to_owned(),
        );
    }
    let described: Vec<String> = journal.iter().map(describe_entry).collect();
    let summary = described.join(", ");
    if call.name == "move_file" {
        let has_create = journal
            .iter()
            .any(|entry| entry.kind == ChangedFileKind::Create);
        let has_delete = journal
            .iter()
            .any(|entry| entry.kind == ChangedFileKind::Delete);
        if has_create && has_delete {
            return settle(
                ToolCallStatus::Ok,
                format!(
                    "Applied before the app stopped: {summary}. Read the files again before changing them further."
                ),
            );
        }
        let parsed = serde_json::from_str::<serde_json::Value>(&call.arguments).ok();
        let arg = |field: &str| {
            parsed
                .as_ref()
                .and_then(|value| value.get(field))
                .and_then(serde_json::Value::as_str)
        };
        let text = if has_create && !has_delete {
            let source = arg("from").unwrap_or("the source file");
            format!(
                "Partially applied before the app stopped: {summary}; the source ({source}) was not removed. Inspect both files before continuing."
            )
        } else if !has_create && has_delete {
            let destination = arg("to").unwrap_or("the destination file");
            format!(
                "Partially applied before the app stopped: {summary}; the destination ({destination}) was not created. Inspect the workspace before continuing."
            )
        } else {
            format!(
                "Partially applied before the app stopped: {summary}. Inspect the workspace before continuing."
            )
        };
        return settle(ToolCallStatus::Interrupted, text);
    }
    if call.name == "delete_file" {
        if journal
            .iter()
            .any(|entry| entry.kind == ChangedFileKind::Delete)
        {
            return settle(
                ToolCallStatus::Ok,
                format!(
                    "Applied before the app stopped: {summary}. Check the workspace before changing files further."
                ),
            );
        }
        return settle(
            ToolCallStatus::Interrupted,
            format!(
                "Partially applied before the app stopped: {summary}. Inspect the workspace before continuing."
            ),
        );
    }
    settle(
        ToolCallStatus::Ok,
        format!(
            "Applied before the app stopped: {summary}. Read the files again before changing them further."
        ),
    )
}

/// `arguments` of a `task` call with `resume` set to the sub-agent chat `child`, so the call
/// carries on that sub-agent instead of starting another.
/// Arguments that are no JSON object stay as they are (a started call had parseable ones).
fn with_resume(arguments: &str, child: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(arguments) {
        Ok(serde_json::Value::Object(mut object)) => {
            object.insert(
                "resume".to_owned(),
                serde_json::Value::String(child.to_owned()),
            );
            serde_json::Value::Object(object).to_string()
        }
        _ => arguments.to_owned(),
    }
}

#[cfg(test)]
mod tests;
