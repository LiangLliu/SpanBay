//! The run loop's environment over a real `AppState`: persistence, usage, history, events and the
//! run's concurrency slot, plus the host's steps of the per-call pipeline.
//!
//! Implement [`RunHost`] for one run. The per-call pipeline's order is the runner's
//! (`spanbay_agent::agent::runner`); the steps that need the app live in `call_steps` (inspect,
//! permission, execute, redact, spill) and `gates` (the approval gate, the cost pause and the
//! [`RunControl`](spanbay_agent::agent::tools::RunControl) tools use to wait on the user, reach
//! the run board and vouch for hosts). Every database call runs on the blocking pool with a
//! cloned `AppState` (the connection is borrowed inside the blocking closure, never held across
//! an `.await`, and the secret store is never called while it is held). The run's status, its
//! summary row and the attention snapshot are kept in step by [`ServiceHost::set_status`].

mod call_steps;
mod gates;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use spanbay_agent::agent::approvals::ApprovalOutcome;
use spanbay_agent::agent::attachments::DocumentSupport;
use spanbay_agent::agent::context::result_cap_bytes;
use spanbay_agent::agent::gate::GateAnswer;
use spanbay_agent::agent::registry::{ActiveRun, CostDecision, SlotGuard};
use spanbay_agent::agent::resume::call_digest;
use spanbay_agent::agent::runner::{
    AskInfo, AssistantDraft, CallAudit, CallCost, CostPause, HistoryEntry, ModelInfo, RunClock,
    RunHost, RunTotals, StepConfig, SystemClock, ToolCall, ToolPlan, add_usage, hub_role,
};
use spanbay_agent::agent::tools::{ToolContext, ToolOutput};
use spanbay_agent_policy::seen_hosts::SeenHosts;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_base::time;
use spanbay_llm::llm::hub::{HubDocumentSource, HubImage, HubMessage, HubPart, HubUsage};
use spanbay_model::agent::failure::AgentFailure;
use spanbay_model::agent::resume::ReplayClass;
use spanbay_model::agent::tools::ToolSource;
use spanbay_model::agent::{
    AgentEvent, AgentMessage, AgentMessageMeta, AgentRole, AgentRunStatus, AgentRunSummary,
    AgentSession, AgentToolCallRecord,
};
use spanbay_model::settings::{Settings, ToolApproval};
use spanbay_store::{agent, write};

use super::attachments::resolve_for_model;
use super::resolve::{Resolved, fingerprint, resolve};
use super::tools::Role;
use super::untracked::UntrackedWatch;
use call_steps::ExpandedNeedlesCache;

/// How strict a mode is: the smaller, the more the user is asked.
const fn strictness(mode: ToolApproval) -> u8 {
    match mode {
        ToolApproval::Ask => 0,
        ToolApproval::AutoReadOnly => 1,
        ToolApproval::AutoAll => 2,
    }
}

/// The permission mode in force for `session_id` now. A sub-agent's chat is never looser than its
/// parent chat's current mode, so switching the parent to a stricter mode binds a
/// running child at its next call. `None` when the chat is gone.
#[cfg(test)]
pub(super) fn session_mode(
    connection: &spanbay_store::DbConnection,
    session_id: &str,
) -> Option<ToolApproval> {
    session_mode_checked(connection, session_id).ok().flatten()
}

/// Propagates storage failures (unlike test helper `session_mode`) so `plan_call` fails
/// closed instead of silently falling back to a stale mode.
fn session_mode_checked(
    connection: &spanbay_store::DbConnection,
    session_id: &str,
) -> Result<Option<ToolApproval>, spanbay_store::StorageError> {
    let Some(session) = agent::get_agent_session(connection, session_id)? else {
        return Ok(None);
    };
    let parent = match session.parent_session_id.as_deref() {
        Some(id) => agent::get_agent_session(connection, id)?,
        None => None,
    };
    Ok(Some(parent.map_or(session.permission_mode, |parent| {
        [session.permission_mode, parent.permission_mode]
            .into_iter()
            .min_by_key(|mode| strictness(*mode))
            .unwrap_or(session.permission_mode)
    })))
}

/// Runs `work` on the blocking pool with a clone of the state.
pub(crate) async fn blocking<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(&AppState) -> T + Send + 'static,
) -> Result<T, AppError> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state))
        .await
        .map_err(|error| AppError::internal(format!("store task failed: {error}")))
}

/// A new message with the defaults of a message nobody has stored yet.
pub(super) fn new_message(
    session_id: &str,
    run_id: Option<&str>,
    role: AgentRole,
    parts: Vec<HubPart>,
) -> AgentMessage {
    AgentMessage {
        id: prefixed_uuid("am"),
        session_id: session_id.to_owned(),
        seq: 0,
        role,
        parts,
        usage: None,
        model: None,
        error: None,
        run_id: run_id.map(str::to_owned),
        partial: false,
        cost_micro_usd: 0,
        cost_currency: None,
        meta: AgentMessageMeta::default(),
        attachments: Vec::new(),
        created_at_ms: time::now_ms(),
    }
}

/// Appends a user message to the chat and returns it with its attachments.
pub(super) fn store_user_message(
    state: &AppState,
    message: &AgentMessage,
) -> Result<AgentMessage, AppError> {
    store_message_taking_steer(state, message, None)
}

/// Appends a user message to the chat and, in the same write, removes the stored steer
/// `steer_id` it was made from: a taken steer is never released again.
fn store_message_taking_steer(
    state: &AppState,
    message: &AgentMessage,
    steer_id: Option<&str>,
) -> Result<AgentMessage, AppError> {
    let store = state.db().conn()?;
    let mut stored = write(&store, |tx| {
        if let Some(id) = steer_id {
            agent::delete_steer(tx, id)?;
        }
        agent::append_agent_message(tx, message)
    })?;
    let mut linked = agent::list_message_attachments(&store, std::slice::from_ref(&stored.id))?;
    if let Some(attachments) = linked.remove(&stored.id) {
        stored.attachments = attachments;
    }
    Ok(stored)
}

/// Writes the run's summary row; a failure only loses a progress marker.
pub(super) async fn persist_run(state: &AppState, summary: AgentRunSummary) {
    let _ = blocking(state, move |state| {
        state.db().write(|tx| agent::update_agent_run(tx, &summary))
    })
    .await;
}

fn enum_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// What a resumed run's host knows from before the restart (D-407, D-409).
#[derive(Default)]
pub(super) struct HostResume {
    /// Answers given on kept gates after the restart, by gate id, each with the digest of the
    /// call it asked about (`None` for a gate that asked about no call): the gate the run opens
    /// again for that call takes it instead of waiting.
    pub answers: HashMap<String, (GateAnswer, Option<String>)>,
    /// Digests of the calls that may have taken effect before the restart: a repeat asks first.
    pub unknown: HashSet<String>,
}

/// What the model may use and what the run knows about its place.
pub(super) struct HostParts {
    pub state: AppState,
    pub run: Arc<ActiveRun>,
    pub session: AgentSession,
    pub settings: Arc<Settings>,
    /// The run's tools, prompt and folder as resolved at its start.
    pub resolved: Resolved,
    /// Whose tools are built: the chat's own agent or a sub-agent.
    pub role: Role,
    pub model_label: String,
    pub model: ModelInfo,
    /// The top-level slot the run holds (`None` for a sub-agent or a background run).
    pub slot: Option<SlotGuard>,
    /// What a resumed run knows from before the restart.
    pub resume: HostResume,
}

/// Audit rows (`agent_tool_calls`) that could not be written since the app started.
pub(crate) static AUDIT_WRITE_FAILURES: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// [`RunHost`] over an `AppState`.
pub(super) struct ServiceHost {
    state: AppState,
    run: Arc<ActiveRun>,
    session: AgentSession,
    settings: Arc<Settings>,
    /// Replaced at a step boundary when the chat's folder, mode, switches or trust changed.
    resolved: Mutex<Arc<Resolved>>,
    role: Role,
    model_label: String,
    model: ModelInfo,
    tool_output_dir: Option<PathBuf>,
    /// Pre-canonicalized app data directory and `$HOME`, computed once per run instead of on
    /// every `plan_call`.
    canonical_data_dir: Option<PathBuf>,
    canonical_home: Option<PathBuf>,
    /// The run's top-level slot was handed to this host (it lives in the run, see
    /// [`ActiveRun::begin_wait`]) and goes when the host does.
    owns_slot: bool,
    clock: SystemClock,
    /// Facts of fallback models that answered this run, by `provider_id/model`.
    served_models: Mutex<std::collections::HashMap<String, ModelInfo>>,
    /// The skills each message of the last loaded history used, for a summary to carry on.
    history_skills: Mutex<Vec<super::skill_delivery::UsedSkills>>,
    /// Hosts a `fetch_url` may reach without a card: named by the user, found by
    /// `web_search` or fetched with the user's approval during this run.
    seen_hosts: Mutex<SeenHosts>,
    /// Highest message `seq` already scanned into `seen_hosts` (avoids re-scanning history from
    /// message 0 on every step), and whether parent-session user messages were loaded once.
    seen_seq_cursor: std::sync::atomic::AtomicI64,
    seen_parent_loaded: std::sync::atomic::AtomicBool,
    /// A plan gate closed in a way that ends the run after this step (approved, timed out).
    end_requested: std::sync::atomic::AtomicBool,
    /// The folder listing taken before the run's first call that can change files outside the
    /// journal, reported on at the run's end.
    untracked: UntrackedWatch,
    /// Cached base64-expanded redaction needles (`>= 8` chars), keyed by the raw needle list
    /// returned from `try_active_redaction_needles` inside `blocking()`.
    expanded_needles_cache: Arc<ExpandedNeedlesCache>,
    /// What a resumed run knows from before the restart; its answers are taken once.
    resume: Mutex<HostResume>,
    /// Tool calls whose internal human gate stayed open when the app quit (D-410), so the
    /// pipeline preserves their placeholder instead of settling them as cancelled.
    suspended_calls: Mutex<HashSet<String>>,
}

impl ServiceHost {
    /// At the run's end: says which files of the folder changed outside the file journal since
    /// the run's first command or MCP call (`untracked_changes`), which the Changes tab cannot
    /// undo.
    pub(super) async fn report_untracked_changes(&self) {
        let chat = self
            .session
            .parent_session_id
            .clone()
            .unwrap_or_else(|| self.session.id.clone());
        if let Some(notice) = self.untracked.report(&self.state, &chat).await {
            self.run.emit(notice);
        }
    }

    pub(super) fn new(parts: HostParts) -> Self {
        let tool_output_dir = parts
            .state
            .data_dirs()
            .map(|dirs| dirs.root.join("tool-output"));
        let canonical_data_dir = parts
            .state
            .data_dirs()
            .map(|dirs| std::fs::canonicalize(&dirs.root).unwrap_or_else(|_| dirs.root.clone()));
        let canonical_home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p));
        let owns_slot = parts.slot.is_some();
        if let Some(guard) = parts.slot {
            parts.run.hold_slot(guard);
        }
        Self {
            owns_slot,
            state: parts.state,
            run: parts.run,
            session: parts.session,
            settings: parts.settings,
            resolved: Mutex::new(Arc::new(parts.resolved)),
            role: parts.role,
            model_label: parts.model_label,
            model: parts.model,
            tool_output_dir,
            canonical_data_dir,
            canonical_home,
            clock: SystemClock,
            served_models: Mutex::default(),
            history_skills: Mutex::default(),
            seen_hosts: Mutex::default(),
            seen_seq_cursor: std::sync::atomic::AtomicI64::new(i64::MIN),
            seen_parent_loaded: std::sync::atomic::AtomicBool::new(false),
            end_requested: std::sync::atomic::AtomicBool::new(false),
            untracked: UntrackedWatch::default(),
            expanded_needles_cache: Arc::default(),
            resume: Mutex::new(parts.resume),
            suspended_calls: Mutex::default(),
        }
    }

    /// Marks `call_id` as having kept its internal human gate open when the app quit.
    pub(super) fn mark_call_suspended(&self, call_id: &str) {
        self.suspended_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(call_id.to_owned());
    }

    /// The answer given after the restart on the kept gate `gate_id`, taken once; for a call,
    /// only while the call is still the one the gate asked about (`digest`).
    fn take_answer(&self, gate_id: &str, digest: Option<&str>) -> Option<GateAnswer> {
        let mut resume = self.resume.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, asked) = resume.answers.get(gate_id)?;
        if asked.as_deref() != digest {
            resume.answers.remove(gate_id);
            return None;
        }
        resume.answers.remove(gate_id).map(|(answer, _)| answer)
    }

    /// Whether `call` repeats one that may have taken effect before the restart.
    fn repeats_unknown(&self, call: &ToolCall) -> bool {
        let resume = self.resume.lock().unwrap_or_else(PoisonError::into_inner);
        !resume.unknown.is_empty()
            && resume
                .unknown
                .contains(&call_digest(&call.name, &call.arguments))
    }

    /// What the run is built from now.
    fn resolved(&self) -> Arc<Resolved> {
        Arc::clone(&self.resolved.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Moves the run to `status`, persists its row and publishes the attention snapshot.
    pub(super) async fn set_status(&self, status: AgentRunStatus, step: Option<&str>) {
        let summary = self.run.update(|summary| {
            summary.status = status;
            summary.status_detail = None;
            if let Some(step) = step {
                summary.last_step = Some(step.to_owned());
            }
        });
        persist_run(&self.state, summary).await;
        self.state.agent.publish_attention();
    }

    /// The user-facing chat id: the parent chat for a sub-agent, or this session itself.
    /// Permission rules and session-level rollups live here so
    /// sub-agents inherit parent Block/Allow rules and never persist rules to hidden child rows.
    fn effective_chat_id(&self) -> &str {
        self.session
            .parent_session_id
            .as_deref()
            .unwrap_or(&self.session.id)
    }

    /// The top-level run of this run's tree (itself, or a sub-agent's parent).
    fn root(&self) -> Arc<ActiveRun> {
        self.run
            .parent_run_id
            .as_deref()
            .and_then(|id| self.state.agent.runs.get(id))
            .unwrap_or_else(|| Arc::clone(&self.run))
    }

    fn context<'a>(
        &'a self,
        resolved: &'a Resolved,
        call_id: &'a str,
        output: Option<spanbay_agent::agent::tools::OutputSink<'a>>,
        events: Option<spanbay_agent::agent::tools::ToolEventSink<'a>>,
    ) -> ToolContext<'a> {
        ToolContext {
            host: Some(&self.state as &(dyn std::any::Any + Send + Sync)),
            control: Some(self),
            data_root: self.state.data_dirs().map(|dirs| dirs.root.as_path()),
            agent: Some(&self.state.agent),
            db: Some(self.state.db()),
            secrets: Some(self.state.secrets().as_ref()),
            settings: &self.settings,
            session_id: &self.session.id,
            run_id: &self.run.run_id,
            call_id,
            workspace_dir: resolved.workspace.as_deref(),
            cancel: &self.run.cancel,
            output,
            events,
            processes: &self.state.agent.processes,
            read_hashes: &self.state.agent.read_hashes,
            result_cap: self.result_cap_bytes(),
        }
    }
}

impl Drop for ServiceHost {
    fn drop(&mut self) {
        if self.owns_slot {
            self.run.drop_slot();
        }
    }
}

impl RunHost for ServiceHost {
    fn emit(&self, event: AgentEvent) {
        self.run.emit(event);
    }

    fn clock(&self) -> &dyn RunClock {
        &self.clock
    }

    fn run_key(&self) -> (String, spanbay_llm::llm::client::CallPurpose) {
        let summary = self.run.summary();
        match summary.parent_run_id {
            Some(root) => (root, spanbay_llm::llm::client::CallPurpose::Subagent),
            None => (summary.run_id, spanbay_llm::llm::client::CallPurpose::Step),
        }
    }

    fn tool_source(&self, name: &str) -> ToolSource {
        self.resolved()
            .registry
            .get(name)
            .map_or(ToolSource::Builtin, |tool| tool.spec().source.clone())
    }

    async fn redact(&self, parts: Vec<HubPart>) -> (Vec<HubPart>, bool) {
        self.redact_parts(parts).await
    }

    async fn load_history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        let seen_cursor = self
            .seen_seq_cursor
            .load(std::sync::atomic::Ordering::Acquire);
        let need_parent = self.session.parent_session_id.is_some()
            && !self
                .seen_parent_loaded
                .load(std::sync::atomic::Ordering::Acquire);
        // A child chat's non-steer user messages are briefs the parent model wrote (a `task`
        // prompt, a board node's brief with upstream outputs): only the user's steers vouch.
        let delegated = self.session.parent_session_id.is_some();
        let (id, parent_id, skills) = (
            self.session.id.clone(),
            need_parent
                .then(|| self.session.parent_session_id.clone())
                .flatten(),
            self.resolved().skills.clone(),
        );
        let (messages, user_texts, max_user_seq, parent_user_texts, used) =
            blocking(&self.state, move |state| {
                let store = state.db().conn()?;
                let mut messages = agent::list_model_history(&store, &id)?;
                // Collect user-authored text BEFORE `attach_skills` and excluding both structurally
                // marked `meta.contexts` and legacy `<context ...>` blocks so mentioned external
                // files or HTTP history can never inject trusted hosts into `seen_hosts`.
                // Only scan messages newer than `seen_cursor` (incremental across steps).
                let mut max_seq = seen_cursor;
                let mut user_texts: Vec<String> = Vec::new();
                for m in &messages {
                    if m.role == AgentRole::User && !m.meta.system && m.seq > seen_cursor {
                        if m.seq > max_seq {
                            max_seq = m.seq;
                        }
                        if !delegated || m.meta.steered {
                            user_texts.extend(m.user_authored_texts().map(str::to_owned));
                        }
                    }
                }
                let parent_user_texts: Vec<String> = match parent_id {
                    Some(pid) => agent::list_model_history(&store, &pid)
                        .unwrap_or_default()
                        .iter()
                        .filter(|m| m.role == AgentRole::User && !m.meta.system)
                        .flat_map(|m| m.user_authored_texts().map(str::to_owned))
                        .collect(),
                    None => Vec::new(),
                };
                let used = super::skill_delivery::attach_skills(
                    &mut messages,
                    &skills,
                    super::skill_delivery::snapshot_root(state).as_deref(),
                );
                Ok::<_, AppError>((messages, user_texts, max_seq, parent_user_texts, used))
            })
            .await??;
        *self
            .history_skills
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = used;
        if need_parent {
            self.seen_parent_loaded
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if max_user_seq > seen_cursor {
            self.seen_seq_cursor
                .store(max_user_seq, std::sync::atomic::Ordering::Release);
        }
        if !parent_user_texts.is_empty() || !user_texts.is_empty() {
            let mut seen = self
                .seen_hosts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for text in &parent_user_texts {
                seen.note_text(text);
            }
            for text in &user_texts {
                seen.note_text(text);
            }
        }
        Ok(messages
            .into_iter()
            .map(|message| HistoryEntry {
                id: message.id,
                summary: message.role == AgentRole::Summary,
                message: HubMessage {
                    role: hub_role(message.role),
                    content: message.parts,
                },
            })
            .collect())
    }

    async fn resolve_attachments(&self, messages: Vec<HubMessage>) -> Vec<HubMessage> {
        // A model that has not been measured gets PDFs natively; a measured "no" gets the text.
        let document = self.model.capabilities.document;
        let caps = DocumentSupport {
            pdf: document.supported
                || document.source == spanbay_llm::llm::capabilities::CapabilitySource::Unknown,
        };
        // The chat's own model is known not to read images or PDFs: the image and pdf roles
        // transcribe them first (D-399).
        let mut messages = messages;
        if self.role == Role::Main {
            let spent = super::transcribe::transcribe_unreadable(
                &self.state,
                &self.run.run_id,
                &self.session.id,
                &self.model,
                &self.run.cancel,
                &mut messages,
            )
            .await;
            // A transcription costs like any call of the run: the cost and token caps see it.
            for (usage, served) in spent {
                let cost = CallCost {
                    model: Some(served.id_form()),
                    ..self.model_info(&served).await.call_cost(&usage)
                };
                if let Err(error) = self
                    .record_usage(
                        &usage,
                        &cost,
                        0,
                        spanbay_llm::llm::client::CallPurpose::Transcribe,
                    )
                    .await
                {
                    spanbay_base::logging::log_line(
                        spanbay_base::logging::LogLevel::Warn,
                        "agent.transcribe",
                        &format!(
                            "could not record a transcription's usage: {}",
                            error.message()
                        ),
                    );
                }
            }
        }
        // Fast path: if no part references an attachment, skip cloning the entire history and
        // hopping onto the blocking pool.
        if !messages_have_attachment_refs(&messages) {
            return messages;
        }
        let fallback = messages.clone();
        blocking(&self.state, move |state| {
            let mut messages = messages;
            resolve_for_model(state, caps, &mut messages);
            messages
        })
        .await
        .unwrap_or(fallback)
    }

    fn steer_pending(&self) -> bool {
        self.run.has_steer()
    }

    async fn drain_steer(&self) -> Result<bool, AppError> {
        let steers = self.run.take_steer();
        if steers.is_empty() {
            return Ok(false);
        }
        let available = self.resolved().skills.clone();
        for steer in steers {
            let mut parts = steer.parts;
            parts.extend(steer.context_parts);
            let mut message = new_message(
                &self.session.id,
                Some(&self.run.run_id),
                AgentRole::User,
                parts,
            );
            message.meta.steered = true;
            message.meta.skills = steer.skills;
            message.meta.contexts = steer.context_meta;
            let skills = available.clone();
            let stored_id = steer.stored_id;
            let (stored, skills_undelivered) = blocking(&self.state, move |state| {
                let undelivered = spanbay_agent::agent::skills::render_skill_blocks(
                    &spanbay_agent::agent::skills::skill_bodies(&skills, &message.meta.skills),
                )
                .1;
                message.meta.skill_snapshots = super::skill_delivery::snapshot_skills(
                    super::skill_delivery::snapshot_root(state).as_deref(),
                    &skills,
                    &message.meta.skills,
                );
                store_message_taking_steer(state, &message, stored_id.as_deref())
                    .map(|stored| (stored, undelivered))
            })
            .await??;
            self.run.emit(AgentEvent::UserMessage {
                message: Box::new(stored),
                skills_undelivered,
            });
        }
        Ok(true)
    }

    async fn drain_process_exits(&self) -> Result<(), AppError> {
        let ended = self
            .state
            .agent
            .processes
            .take_finished_unreported(&self.session.id);
        for process in ended {
            let line = super::run::background_exit_line(&process);
            let mut message = new_message(
                &self.session.id,
                Some(&self.run.run_id),
                AgentRole::User,
                vec![HubPart::text(line.clone())],
            );
            message.meta.system = true;
            blocking(&self.state, move |state| {
                store_user_message(state, &message)
            })
            .await??;
            self.run.emit(AgentEvent::coded_notice(
                "process_exited",
                line,
                &[
                    ("process", process.id.clone()),
                    ("command", process.command.clone()),
                ],
            ));
        }
        Ok(())
    }

    async fn save_partial(&self, message_id: &str, parts: Vec<HubPart>) {
        let (session, run, id) = (
            self.session.id.clone(),
            self.run.run_id.clone(),
            message_id.to_owned(),
        );
        let _ = blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| agent::upsert_partial_assistant_fast(tx, &session, &run, &id, parts))
        })
        .await;
    }

    async fn save_assistant(&self, draft: AssistantDraft) -> Result<AgentMessage, AppError> {
        let message = self.assistant_message(draft);
        blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| agent::append_agent_message(tx, &message))
                .map_err(AppError::from)
        })
        .await?
    }

    async fn save_tool_turn(
        &self,
        draft: AssistantDraft,
    ) -> Result<(AgentMessage, AgentMessage), AppError> {
        let assistant = self.assistant_message(draft);
        let tool = new_message(
            &self.session.id,
            Some(&self.run.run_id),
            AgentRole::Tool,
            Vec::new(),
        );
        blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| agent::append_assistant_with_pending_results(tx, &assistant, &tool))
                .map_err(AppError::from)
        })
        .await?
    }

    async fn save_tool_result(
        &self,
        tool_message_id: &str,
        result: HubPart,
    ) -> Result<(), AppError> {
        let HubPart::ToolResult { call_id, .. } = &result else {
            return Err(AppError::internal("a tool result part was expected"));
        };
        let (message_id, call_id) = (tool_message_id.to_owned(), call_id.clone());
        // The call's allowance use is stored with its result, so a crash keeps it (D-407).
        let (run_id, counters) = (self.run.run_id.clone(), self.run.counters());
        // A message deleted meanwhile leaves no slot to fill; the result is simply not stored.
        blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| {
                    agent::update_tool_result_part(tx, &message_id, &call_id, &result)?;
                    agent::set_run_counters(tx, &run_id, &counters)
                })
                .map_err(AppError::from)
        })
        .await?
    }

    async fn save_tool_results(
        &self,
        tool_message_id: &str,
        results: Vec<HubPart>,
    ) -> Result<(), AppError> {
        if results.is_empty() {
            return Ok(());
        }
        let message_id = tool_message_id.to_owned();
        let (run_id, counters) = (self.run.run_id.clone(), self.run.counters());
        blocking(&self.state, move |state| {
            let mut updates: Vec<(&str, &HubPart)> = Vec::with_capacity(results.len());
            for part in &results {
                let HubPart::ToolResult { call_id, .. } = part else {
                    return Err(AppError::internal("a tool result part was expected"));
                };
                updates.push((call_id.as_str(), part));
            }
            state
                .db()
                .write(|tx| {
                    agent::update_tool_result_parts(tx, &message_id, &updates)?;
                    agent::set_run_counters(tx, &run_id, &counters)
                })
                .map_err(AppError::from)
        })
        .await?
    }

    async fn save_summary(
        &self,
        text: String,
        compacted_through: &str,
    ) -> Result<AgentMessage, AppError> {
        let (session, run, through) = (
            self.session.id.clone(),
            self.run.run_id.clone(),
            compacted_through.to_owned(),
        );
        let (skills, skill_snapshots) = super::skill_delivery::used_through(
            &self
                .history_skills
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            compacted_through,
        );
        let meta = AgentMessageMeta {
            skills,
            skill_snapshots,
            ..AgentMessageMeta::default()
        };
        blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| {
                    agent::append_compaction_summary(
                        tx,
                        &session,
                        Some(&run),
                        vec![HubPart::text(text)],
                        &through,
                        meta,
                    )
                })
                .map_err(AppError::from)
        })
        .await?
    }

    async fn record_call(&self, audit: CallAudit) {
        // The wait for an answer starts when the card appears (AI-observe-5).
        let requested_ms = (audit.state == "approval-requested").then(time::now_ms);
        let record = AgentToolCallRecord {
            session_id: self.session.id.clone(),
            call_id: audit.call_id,
            run_id: self.run.run_id.clone(),
            message_id: Some(audit.message_id),
            name: audit.name,
            class: enum_name(&audit.class),
            state: audit.state.to_owned(),
            args_json: audit.arguments,
            risk: audit.risk.to_owned(),
            decided_by: audit.decided_by,
            decision: audit.decision.map(str::to_owned),
            decided_ms: audit.decided_ms,
            started_ms: audit.started_ms,
            ended_ms: audit.ended_ms,
            exit_code: audit.exit_code,
            truncated: audit.truncated,
            output_bytes: audit.output_bytes,
            spill_ref: audit.spill_ref,
            requested_ms,
        };
        let written = blocking(&self.state, move |state| {
            state.db().write(|tx| agent::upsert_tool_call(tx, &record))
        })
        .await;
        if let Err(error) = written
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()))
        {
            let failures =
                AUDIT_WRITE_FAILURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Error,
                "agent.audit",
                &format!("audit row of a tool call not written ({failures} so far): {error}"),
            );
        }
    }

    async fn model_info(&self, served: &spanbay_llm::llm::records::ModelRef) -> ModelInfo {
        let key = served.id_form();
        let cached = self
            .served_models
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        if let Some(info) = cached {
            return info;
        }
        let info = super::model_info::model_facts(
            &self.state,
            served.provider_id.clone(),
            served.model.clone(),
        )
        .await;
        self.served_models
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, info.clone());
        info
    }

    async fn record_usage(
        &self,
        usage: &HubUsage,
        cost: &CallCost,
        context_tokens: u64,
        purpose: spanbay_llm::llm::client::CallPurpose,
    ) -> Result<RunTotals, AppError> {
        use spanbay_llm::llm::client::CallPurpose;
        let cost_micro = cost.micro_or_zero();
        let currency = cost.micro.and(cost.currency.as_deref());
        let mut next = self.run.summary();
        if !matches!(purpose, CallPurpose::Compaction | CallPurpose::Transcribe) {
            next.iterations += 1;
        }
        // A transcription is no prompt of the chat: the context gauge stays.
        let gauge = purpose != CallPurpose::Transcribe;
        add_usage(&mut next.usage, usage);
        next.cost_micro_usd = next.cost_micro_usd.saturating_add(cost_micro);
        next.model_label.clone_from(&self.model_label);
        next.last_step = Some("model".to_owned());
        if let Some(currency) = currency.filter(|_| cost_micro > 0 || next.cost_currency.is_none())
        {
            next.cost_currency = Some(currency.to_owned());
        }
        // The run's ledger first, so the counters stored with this call include it (D-407).
        if let Some(currency) = currency {
            self.run.add_cost(currency, cost_micro);
            if let Some(parent) = self
                .run
                .parent_run_id
                .as_deref()
                .and_then(|id| self.state.agent.runs.get(id))
            {
                parent.add_cost(currency, cost_micro);
            }
        }
        let part = match purpose {
            CallPurpose::Compaction => "compaction",
            CallPurpose::Subagent => "subagent",
            CallPurpose::Step | CallPurpose::Title | CallPurpose::Transcribe => "main",
        };
        let tokens = usage
            .input_tokens
            .unwrap_or(0)
            .saturating_add(usage.output_tokens.unwrap_or(0));
        let reported = usage.input_tokens.is_some() || usage.output_tokens.is_some();
        let priced = currency.map(|currency| (currency, cost_micro));
        let model = if priced.is_none() && reported {
            cost.model.as_deref().unwrap_or(&self.model_label)
        } else {
            ""
        };
        self.root().note_call(part, priced, model, tokens);
        let (session, parent_session, call_usage, proposed, awake_ms, timed_out, counters) = (
            self.session.id.clone(),
            self.session.parent_session_id.clone(),
            usage.clone(),
            next.clone(),
            self.run.awake_ms(),
            self.run.approval_timed_out(),
            self.run.counters(),
        );
        blocking(&self.state, move |state| {
            state.db().write(|tx| -> Result<(), AppError> {
                if gauge {
                    agent::add_session_usage(
                        tx,
                        &session,
                        &call_usage,
                        cost_micro,
                        context_tokens,
                    )?;
                } else {
                    agent::add_session_usage_rollup(tx, &session, &call_usage, cost_micro)?;
                }
                if let Some(parent) = &parent_session {
                    agent::add_session_usage_rollup(tx, parent, &call_usage, cost_micro)?;
                }
                agent::update_agent_run(tx, &proposed)?;
                agent::set_agent_run_extras(
                    tx,
                    &proposed.run_id,
                    proposed.cost_currency.as_deref(),
                    awake_ms,
                    timed_out,
                )?;
                agent::set_run_counters(tx, &proposed.run_id, &counters)?;
                Ok(())
            })
        })
        .await??;
        let summary = self.run.update(|summary| {
            summary.iterations = next.iterations;
            summary.usage = next.usage;
            summary.cost_micro_usd = next.cost_micro_usd;
            summary.model_label = next.model_label;
            summary.last_step = next.last_step;
            summary.cost_currency = next.cost_currency;
        });
        let totals = RunTotals {
            usage: summary.usage.clone(),
            // The `Usage` event's figure is in this call's currency: the tree's spend in it.
            cost_micro: currency.map_or(0, |currency| self.run.total_cost_micro(currency)),
        };
        Ok(totals)
    }

    fn run_tokens(&self) -> u64 {
        self.root().tokens_used()
    }

    fn cap_passes(&self, key: &str) -> Option<i64> {
        Some(self.root().cap_passes(key))
    }

    fn set_cap_passes(&self, key: &str, passes: i64) {
        self.root().set_cap_passes(key, passes);
    }

    fn run_cost_micro(&self, currency: &str) -> i64 {
        // A sub-agent is capped with the whole tree: its parent's total already holds the
        // child's spend as it happens (`record_usage`).
        self.run
            .parent_run_id
            .as_deref()
            .and_then(|id| self.state.agent.runs.get(id))
            .map_or_else(
                || self.run.total_cost_micro(currency),
                |parent| parent.total_cost_micro(currency),
            )
    }

    fn parallel_safe(&self, name: &str) -> bool {
        self.resolved()
            .registry
            .get(name)
            .is_some_and(|tool| tool.spec().parallel_safe)
    }

    async fn plan_call(&self, call: &ToolCall) -> ToolPlan {
        self.plan(call).await
    }

    async fn request_approval(&self, call: &ToolCall, ask: &AskInfo) -> ApprovalOutcome {
        self.approval(call, ask).await
    }

    async fn run_tool(&self, call: &ToolCall) -> ToolOutput {
        self.execute(call).await
    }

    async fn await_cost_decision(&self, pause: &CostPause<'_>) -> Option<CostDecision> {
        self.cost_gate(pause).await
    }

    fn approval_timeout_s(&self) -> u32 {
        self.state.settings().ai.agent.approval_timeout_s
    }

    fn take_end_request(&self) -> bool {
        self.end_requested
            .swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    fn superseded(&self, call_id: &str) -> bool {
        self.run.take_superseded(call_id)
    }

    fn result_cap_bytes(&self) -> usize {
        result_cap_bytes(self.model.context_limit)
    }

    fn folder_untrusted(&self) -> bool {
        let resolved = self.resolved();
        resolved.workspace.is_some() && !resolved.fingerprint.folder_trusted()
    }

    async fn spill_output(&self, call_id: &str, text: String) -> Option<u64> {
        self.spill(call_id, text).await
    }

    async fn working_state_summary(&self) -> Option<String> {
        let session_id = self.session.id.clone();
        let chat_id = self.effective_chat_id().to_owned();
        let state = self.state.clone();
        let (todos, changes) = blocking(&state, move |state| {
            let store = match state.db().conn() {
                Ok(store) => store,
                Err(error) => {
                    spanbay_base::logging::log_line(
                        spanbay_base::logging::LogLevel::Warn,
                        "agent.summary",
                        &format!("could not borrow database for working state summary: {error}"),
                    );
                    return (Vec::new(), Vec::new());
                }
            };
            let todos = agent::get_agent_session(&store, &session_id)
                .ok()
                .flatten()
                .map(|s| s.todos)
                .unwrap_or_default();
            let changes = agent::list_chat_file_changes(&store, &chat_id).unwrap_or_default();
            (todos, changes)
        })
        .await
        .ok()?;
        let mut lines = Vec::new();
        let active_todos: Vec<String> = todos
            .into_iter()
            .filter(|t| {
                !matches!(
                    t.status,
                    spanbay_model::agent::AgentTodoStatus::Completed
                        | spanbay_model::agent::AgentTodoStatus::Cancelled
                )
            })
            .take(15)
            .map(|t| {
                let tag = match t.status {
                    spanbay_model::agent::AgentTodoStatus::InProgress => "in_progress",
                    spanbay_model::agent::AgentTodoStatus::Pending => "pending",
                    spanbay_model::agent::AgentTodoStatus::Completed => "completed",
                    spanbay_model::agent::AgentTodoStatus::Cancelled => "cancelled",
                };
                format!("- [{tag}] ({}) {}", t.id, t.content)
            })
            .collect();
        if !active_todos.is_empty() {
            lines.push(format!("Active todos:\n{}", active_todos.join("\n")));
        }
        let mut touched: Vec<String> = Vec::new();
        for ch in changes
            .into_iter()
            .filter(|c| c.status == spanbay_model::agent::FileChangeStatus::Pending)
        {
            if !touched.contains(&ch.path) {
                touched.push(ch.path);
                if touched.len() >= 20 {
                    break;
                }
            }
        }
        if !touched.is_empty() {
            lines.push(format!("Pending modified files: {}", touched.join(", ")));
        }
        let running_procs: Vec<String> = self
            .state
            .agent
            .processes
            .list(Some(&self.session.id))
            .into_iter()
            .filter(|p| p.state == spanbay_agent::agent::tools::process::ProcessState::Running)
            .map(|p| format!("{} ({})", p.id, p.command))
            .collect();
        if !running_procs.is_empty() {
            lines.push(format!(
                "Running background processes: {}",
                running_procs.join("; ")
            ));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn record_failure(&self, failure: AgentFailure) {
        self.run.set_failure(failure);
    }

    fn replay_class(&self, name: &str) -> ReplayClass {
        self.resolved()
            .registry
            .get(name)
            .map_or(ReplayClass::Pure, |tool| ReplayClass::of(tool.spec()))
    }

    async fn mark_started(&self, call: &ToolCall, replay: ReplayClass, started_ms: i64) -> bool {
        let (session, call_id) = (self.session.id.clone(), call.id.clone());
        let marked = blocking(&self.state, move |state| {
            state.db().write(|tx| {
                agent::mark_tool_call_started(tx, &session, &call_id, replay, started_ms)
            })
        })
        .await;
        let marked = matches!(marked, Ok(Ok(true)));
        if !marked {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.audit",
                &format!("could not mark call {} as started", call.id),
            );
        }
        marked
    }

    fn suspending(&self) -> bool {
        self.run.is_suspending()
    }

    fn call_suspended(&self, call_id: &str) -> bool {
        self.suspended_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(call_id)
    }

    fn context_state(&self) -> spanbay_agent::agent::context::ContextState {
        self.state.agent.runs.context_state(&self.session.id)
    }

    fn save_context_state(&self, state: &spanbay_agent::agent::context::ContextState) {
        self.state
            .agent
            .runs
            .set_context_state(&self.session.id, state);
    }

    async fn step_config(&self) -> Option<StepConfig> {
        let id = self.session.id.clone();
        let plan = self.role == Role::Main && self.state.agent.plan_active(&id);
        let current = self.resolved();
        let session = blocking(&self.state, move |state| {
            let session = match state.db().conn() {
                Ok(store) => agent::get_agent_session(&store, &id).ok().flatten()?,
                Err(error) => {
                    spanbay_base::logging::log_line(
                        spanbay_base::logging::LogLevel::Warn,
                        "agent.step",
                        &format!("could not borrow database for step config {id}: {error}"),
                    );
                    return None;
                }
            };
            let fresh = fingerprint(state, &session, plan);
            Some((session, fresh))
        })
        .await
        .ok()
        .flatten()?;
        let (session, fresh) = session;
        if fresh == current.fingerprint {
            return None;
        }
        let next = resolve(&self.state, &session, &self.model, self.role, true).await;
        let config = StepConfig {
            system: Some(next.system.clone()),
            tools: next.specs.clone(),
            native_web_search: next.native_web_search,
        };
        *self.resolved.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(next);
        Some(config)
    }
}

impl ServiceHost {
    fn assistant_message(&self, draft: AssistantDraft) -> AgentMessage {
        AgentMessage {
            id: draft.id,
            usage: draft.usage,
            model: Some(draft.model),
            error: draft.error,
            cost_micro_usd: draft.cost.micro_or_zero(),
            cost_currency: draft.cost.micro.and(draft.cost.currency.clone()),
            meta: AgentMessageMeta {
                served_model: draft.served_model,
                reasoning_effort: draft.reasoning_effort,
                ttft_ms: draft.ttft_ms,
                stream_ms: draft.stream_ms,
                error_kind: draft.error_kind,
                failure: draft.failure,
                ..AgentMessageMeta::default()
            },
            ..new_message(
                &self.session.id,
                Some(&self.run.run_id),
                AgentRole::Assistant,
                draft.parts,
            )
        }
    }
}

fn parts_have_attachment_ref(parts: &[HubPart]) -> bool {
    parts.iter().any(|part| match part {
        HubPart::Image {
            image: HubImage::AttachmentRef { .. },
            ..
        } => true,
        HubPart::Document { document } => {
            matches!(document.source, HubDocumentSource::AttachmentRef { .. })
        }
        HubPart::ToolResult { content, .. } => parts_have_attachment_ref(content),
        _ => false,
    })
}

fn messages_have_attachment_refs(messages: &[HubMessage]) -> bool {
    messages
        .iter()
        .any(|message| parts_have_attachment_ref(&message.content))
}
