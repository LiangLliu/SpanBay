//! The run lifecycle: start, subscribe, stop, steer, list, continue, edit, retry, compact, queue.
//!
//! Create runs in the registry, drive each on its own task and end each with
//! exactly one `Done` or `Error` event, persisting its row at every transition. A start returns at
//! once with the ids; everything the model does reaches the shell through the run's replayable
//! event stream (`agent_run_subscribe`). Top-level runs wait `Queued` for one of
//! `ai.agent.max_concurrent_runs` slots; a run waiting for approval holds none. The per-chat queue
//! (persisted by the store) runs on when a run ends `Completed` and pauses (in memory) when one
//! ends any other way, until `agent_queue_resume`.

use std::sync::Arc;

use futures_util::future::BoxFuture;

use spanbay_agent::agent::attachments::attachment_parts;
use spanbay_agent::agent::attention::FinishedRun;
use spanbay_agent::agent::compaction;
use spanbay_agent::agent::dto::{
    AgentRunInput, AgentRunStarted, AgentSubscribeTarget, ContextRef, ContextUse,
};
use spanbay_agent::agent::failure::error_kind_name;
use spanbay_agent::agent::gate::{GateAnswer, GateKind};
use spanbay_agent::agent::registry::{ActiveRun, CostDecision, SteerMessage};
use spanbay_agent::agent::runner::{CompactionPolicy, CostCap, ModelInfo, RunHost, RunInput};
use spanbay_app_state::AppState;
use spanbay_base::cancel::CancelToken;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_base::time;
use spanbay_llm::llm::client::ChatTarget;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::board::BoardMode;
use spanbay_model::agent::{
    AgentEnvelope, AgentEvent, AgentMessage, AgentRole, AgentRunKind, AgentRunResult,
    AgentRunStatus, AgentRunSummary, AgentSession, AgentStopReason, AgentTarget, FileChange,
    FileChangeStatus, MessageContextRef, QueuedContent, QueuedTurn, SkillUndelivered,
};
use spanbay_model::events::{EventSink, Sequenced};
use spanbay_model::settings::AgentFallbacks;
use spanbay_store::{agent, agent::SpanBayBinding};

use super::attachments::load_sendable;
use super::host::{HostParts, HostResume, ServiceHost, blocking, new_message, store_user_message};
use super::lifecycle::{Begun, Launch, Resume, run_to_end};
use super::model_info::resolve_model;
use super::resolve::{Resolved, resolve};
use super::sessions::{
    DEFAULT_TITLE, agent_message_prepare_edit, agent_message_prepare_retry, ensure_model_usable,
    ensure_ready, load_session, validate_user_parts,
};
use super::tools::Role;

/// Maximum characters retained when deriving a provisional title from the user's first question.
pub(super) const PROVISIONAL_TITLE_MAX_CHARS: usize = 30;

/// The client target of a run on `target`: a named model brings the agent fallback chain of the
/// run's usage site (`ai.agent.fallbacks`: its sub-agent role, else the main chain); a pinned
/// model has none.
fn chat_target(target: &AgentTarget, fallbacks: &AgentFallbacks, run: &ActiveRun) -> ChatTarget {
    match target {
        AgentTarget::Named { name } => ChatTarget::Named {
            name: name.clone(),
            fallbacks: fallbacks.for_role(run.summary().role).to_vec(),
        },
        AgentTarget::Pinned {
            provider_id,
            key_id,
            model,
        } => ChatTarget::Pinned {
            provider_id: provider_id.clone(),
            key_id: key_id.clone(),
            model: model.clone(),
        },
    }
}

/// The automatic title of a chat's first message: the first words the user wrote. A message that
/// only hands over context objects ("Ask agent" without text) is named after the first one's
/// label; the tagged context text never reaches the title.
pub(super) fn title_of(parts: &[HubPart]) -> String {
    let mut own = String::new();
    let mut label = None;
    for part in parts {
        if let HubPart::Text { text, .. } = part {
            match super::context_payload::label_of(text) {
                Some(found) => {
                    label.get_or_insert(found);
                }
                None => {
                    own.push_str(text);
                    own.push(' ');
                }
            }
        }
    }
    let named = title_from(&own);
    if named.is_empty() {
        label.map(title_from).unwrap_or_default()
    } else {
        named
    }
}

/// Derives a single-line provisional title from the user's first question, collapsing whitespace
/// and truncating overly long questions to `PROVISIONAL_TITLE_MAX_CHARS` characters.
pub(super) fn title_from(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= PROVISIONAL_TITLE_MAX_CHARS {
        collapsed
    } else {
        let prefix: String = collapsed
            .chars()
            .take(PROVISIONAL_TITLE_MAX_CHARS.saturating_sub(1))
            .collect();
        format!("{}…", prefix.trim_end())
    }
}

/// The message parts of a user message: text, then the attachments (checked for sending).
fn user_parts(
    state: &AppState,
    text: &str,
    attachment_ids: &[String],
) -> Result<Vec<HubPart>, AppError> {
    let attachments = if attachment_ids.is_empty() {
        Vec::new()
    } else {
        load_sendable(state, attachment_ids)?
    };
    let parts = attachment_parts(&attachments, text.trim());
    validate_user_parts(&parts)?;
    Ok(parts)
}

/// What starts a run's user message.
enum Turn {
    /// A new message, stored when the run is created.
    New {
        parts: Vec<HubPart>,
        skills: Vec<String>,
        contexts: Vec<MessageContextRef>,
        /// The SpanBay workspace and environment to bind a chat that has none yet.
        bind: Option<(String, Option<String>)>,
    },
    /// A message [`super::sessions::agent_message_prepare_edit`] or
    /// [`super::sessions::agent_message_prepare_retry`] already stored.
    Stored(Box<AgentMessage>),
}

pub(super) fn initial_summary(
    session_id: &str,
    kind: AgentRunKind,
    target: &AgentTarget,
) -> AgentRunSummary {
    AgentRunSummary {
        run_id: prefixed_uuid("ar"),
        session_id: session_id.to_owned(),
        kind,
        parent_run_id: None,
        parent_call_id: None,
        status: AgentRunStatus::Queued,
        model_label: target.label(),
        target: Some(target.clone()),
        iterations: 0,
        usage: spanbay_llm::llm::hub::HubUsage::default(),
        cost_micro_usd: 0,
        started_at_ms: time::now_ms(),
        finished_at_ms: None,
        last_event_ms: None,
        last_step: None,
        stop_reason: None,
        error_kind: None,
        error: None,
        last_seq: 0,
        failure: None,
        role: None,
        cost_currency: None,
        cap_inapplicable: None,
        status_detail: None,
        resume: None,
    }
}

/// One line per background process of the chat that ended while no run was going, for the first
/// message of the next run: the model learns what finished meanwhile.
fn background_exit_notes(state: &AppState, session_id: &str) -> Vec<HubPart> {
    state
        .agent
        .processes
        .take_finished_unreported(session_id)
        .into_iter()
        .map(|process| HubPart::text(background_exit_line(&process)))
        .collect()
}

/// What the model reads about a background process that ended (once, and how it ended).
pub(super) fn background_exit_line(
    process: &spanbay_agent::agent::tools::BackgroundProcess,
) -> String {
    use spanbay_agent::agent::tools::ProcessState;
    let how = match (process.state, process.exit_code) {
        (ProcessState::Exited, Some(code)) => format!("exited with code {code}"),
        (ProcessState::Exited, None) | (ProcessState::Running, _) => "exited".to_owned(),
        (ProcessState::Killed, _) => "was stopped".to_owned(),
        (ProcessState::Expired, _) => "was stopped at its lifetime limit".to_owned(),
    };
    format!(
        "[Background process {} (`{}`) {how}.]",
        process.id, process.command
    )
}

/// Registers a run for `session_id` and stores its row and (for a new turn) its user message.
/// Blocking (the store). The registry refuses a second active run of the chat before anything is
/// written.
fn begin(state: &AppState, session_id: &str, turn: Turn) -> Result<Begun, AppError> {
    let mut session = load_session(state, session_id)?;
    ensure_model_usable(state, session.target.as_ref())?;
    let target = session
        .target
        .clone()
        .ok_or_else(super::sessions::no_model)?;
    let run = ActiveRun::new(
        initial_summary(session_id, AgentRunKind::Main, &target),
        CancelToken::new(),
    );
    state.agent.runs.register(&run)?;
    let stored = (|| {
        // The user goes on in the chat: an interrupted run there is not resumed any more.
        super::resume::dismiss_session(state, session_id)?;
        let settings = state.settings();
        let mut title = None;
        let user = match turn {
            Turn::New {
                parts,
                skills,
                contexts,
                bind,
            } => {
                // Only once the chat is known to take this turn.
                if let Some((workspace_id, environment_id)) = &bind {
                    bind_workspace(state, session_id, workspace_id, environment_id.as_deref())?;
                }
                let parts = background_exit_notes(state, session_id)
                    .into_iter()
                    .chain(parts)
                    .collect::<Vec<_>>();
                if session.title == DEFAULT_TITLE
                    && !session.title_locked
                    && settings.ai.agent.auto_title
                {
                    let has_prior_user_turn =
                        agent::agent_session_has_user_messages(&*state.db().conn()?, session_id)?;
                    if !has_prior_user_turn {
                        let named = title_of(&parts);
                        if !named.is_empty() {
                            session.title.clone_from(&named);
                            session.updated_at_ms = time::now_ms();
                            state
                                .db()
                                .write(|tx| agent::save_agent_session(tx, &session))?;
                            title = Some(named);
                        }
                    }
                }
                let mut message =
                    new_message(session_id, Some(&run.run_id), AgentRole::User, parts);
                message.meta.skill_snapshots =
                    super::skill_delivery::snapshot_for_session(state, &session, &skills);
                message.meta.skills = skills;
                message.meta.contexts = contexts;
                store_user_message(state, &message)?
            }
            Turn::Stored(message) => *message,
        };
        state
            .db()
            .write(|tx| agent::insert_agent_run(tx, &run.summary()))?;
        Ok::<_, AppError>((user, title))
    })();
    match stored {
        Ok((user, title)) => Ok(Begun {
            run,
            session,
            user: Some(user),
            title,
            resume: None,
        }),
        Err(error) => {
            state.agent.runs.discard(&run.run_id);
            Err(error)
        }
    }
}

/// The cost caps in force, one per currency whose setting is on, whatever the run's own model is
/// priced in: a sub-agent on another model spends in its own currency.
pub(super) fn cost_caps(settings: &spanbay_model::settings::Settings) -> Vec<CostCap> {
    [
        ("USD", settings.ai.agent.cost_cap_usd),
        ("CNY", settings.ai.agent.cost_cap_cny),
    ]
    .into_iter()
    .filter_map(|(currency, cap)| {
        // `as` saturates; a cap below one millionth is no cap.
        let micro = (cap? * 1_000_000.0).round() as i64;
        (micro > 0).then(|| CostCap {
            micro,
            currency: currency.to_owned(),
        })
    })
    .collect()
}

/// Registers the run and spawns its driver; returns the ids. `board_mode` (the composer's board
/// switch) applies once the run is registered, before it reads it.
async fn launch(
    state: &AppState,
    session_id: &str,
    turn: Turn,
    board_mode: Option<BoardMode>,
) -> Result<AgentRunStarted, AppError> {
    let id = session_id.to_owned();
    let begun = blocking(state, move |state| begin(state, &id, turn)).await??;
    if let Some(mode) = board_mode {
        state.agent.set_board_mode(session_id, mode);
    }
    let started = AgentRunStarted {
        run_id: begun.run.run_id.clone(),
        session_id: session_id.to_owned(),
        user_message_id: begun
            .user
            .as_ref()
            .map(|user| user.id.clone())
            .unwrap_or_default(),
    };
    state.agent.publish_attention();
    // A panic inside the run (a dependency's) must not leave the chat marked as answering.
    let (watched, run) = (state.clone(), Arc::clone(&begun.run));
    let driven = state.clone();
    let task = tokio::spawn(async move {
        run_to_end(&driven, begun, Launch::Main).await;
    });
    tokio::spawn(async move {
        if task.await.is_err() {
            let error = AppError::internal("the run stopped unexpectedly");
            finish(&watched, &run, Err(error)).await;
        }
    });
    Ok(started)
}

/// Starts a run that answers a new message in a chat.
///
/// Returns as soon as the run is registered and the message stored; the run executes on its own
/// task (`Queued` until a concurrency slot is free) and reports through `agent_run_subscribe`.
/// A blank message without attachments, a chat without a model and attachments the model cannot
/// take are validation errors; a chat that already has an active run is a conflict. The chat is
/// titled from the message's first words unless the user named it.
///
/// # Errors
/// [`AppError::NotFound`], [`AppError::Validation`], [`AppError::Conflict`] as above.
pub async fn agent_run_start(
    state: &AppState,
    input: AgentRunInput,
) -> Result<AgentRunStarted, AppError> {
    let AgentRunInput {
        session_id,
        text,
        attachment_ids,
        skills,
        workspace_id,
        environment_id,
        contexts,
        context_use,
        board_mode,
    } = input;
    let (parts, context_meta, bind) = {
        let (state, text, id) = (state.clone(), text, session_id.clone());
        blocking(&state.clone(), move |_| {
            // Refused before the binding and attachments are touched.
            let session = load_session(&state, &id)?;
            ensure_model_usable(&state, session.target.as_ref())?;
            let session = (!contexts.is_empty()).then_some(session);
            let workspace_dir = session.as_ref().and_then(|s| s.workspace_dir.as_deref());
            let bound_workspace_id = session
                .as_ref()
                .and_then(|s| s.spanbay_workspace_id.as_deref())
                .or(workspace_id.as_deref());
            // A message may be nothing but the objects it hands over ("Ask agent").
            let mut parts =
                if contexts.is_empty() || !text.trim().is_empty() || !attachment_ids.is_empty() {
                    user_parts(&state, &text, &attachment_ids)?
                } else {
                    Vec::new()
                };
            let (ctx_parts, ctx_meta) = super::context_payload::context_parts(
                &state,
                workspace_dir,
                bound_workspace_id,
                &contexts,
                context_use,
            )?;
            parts.extend(ctx_parts);
            let bind = workspace_id.map(|workspace| (workspace, environment_id));
            Ok::<_, AppError>((parts, ctx_meta, bind))
        })
        .await??
    };
    // The user is in this chat: what it finished earlier is no longer news.
    super::board::session_seen(state, &session_id).await;
    launch(
        state,
        &session_id,
        Turn::New {
            parts,
            skills,
            contexts: context_meta,
            bind,
        },
        Some(board_mode),
    )
    .await
}

/// Binds the chat to the SpanBay workspace and environment that are active now when it has none
/// yet (its first message). A bound chat keeps its binding whatever the user opens later; only
/// [`super::sessions::agent_session_bind_spanbay`] changes it, while the chat is idle.
fn bind_workspace(
    state: &AppState,
    session_id: &str,
    workspace_id: &str,
    environment_id: Option<&str>,
) -> Result<(), AppError> {
    state.db().write(|tx| -> Result<(), AppError> {
        if agent::session_spanbay_binding(tx, session_id)?.is_some() {
            return Ok(());
        }
        let binding = SpanBayBinding {
            workspace_id: workspace_id.to_owned(),
            environment_id: environment_id.map(str::to_owned),
        };
        agent::set_session_spanbay_binding(tx, session_id, Some(&binding))?;
        Ok(())
    })
}

/// The file changes the turn that holds `message_id` left pending, newest first: what "This turn
/// changed 3 files. Undo them first?" counts.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat.
pub fn agent_turn_changes(
    state: &AppState,
    session_id: &str,
    message_id: &str,
) -> Result<Vec<FileChange>, AppError> {
    load_session(state, session_id)?;
    let mut rows: Vec<FileChange> =
        agent::turn_file_changes(&*state.db().conn()?, session_id, message_id)?
            .into_iter()
            .filter(|row| {
                matches!(
                    row.status,
                    FileChangeStatus::Pending | FileChangeStatus::Conflict
                )
            })
            .collect();
    rows.reverse();
    Ok(rows)
}

/// Undoes the pending changes of the turn first (the "Undo and retry" choice). Stops at a file
/// that changed since, naming it, so the retry never starts on a half-undone folder.
fn undo_turn_changes(state: &AppState, session_id: &str, message_id: &str) -> Result<(), AppError> {
    let ids: Vec<String> = agent_turn_changes(state, session_id, message_id)?
        .into_iter()
        .map(|row| row.id)
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let touched = super::changes::agent_change_undo(state, &ids, false)?;
    match touched
        .iter()
        .find(|row| row.status == FileChangeStatus::Conflict)
    {
        Some(row) => Err(AppError::conflict(format!(
            "{} changed since the agent edited it; undo stopped there",
            row.path
        ))),
        None => Ok(()),
    }
}

/// Undoes the pending changes of the turn that holds `message_id` before an edit or retry
/// truncates it, once the chat could start the run that follows (D-393).
fn undo_before_truncation(
    state: &AppState,
    session_id: &str,
    message_id: &str,
) -> Result<(), AppError> {
    ensure_ready(state, &*state.db().conn()?, session_id)?;
    undo_turn_changes(state, session_id, message_id)
}

/// Edit: replaces `message_id` and every later message with the new text and starts the run
/// that answers it. With `undo_first` the turn's pending file changes are undone first; an undo
/// that stops at a changed file leaves the chat untouched.
///
/// # Errors
/// As [`agent_message_prepare_edit`] and [`agent_run_start`]; [`AppError::Conflict`]
/// when an undo stops at a changed file.
pub async fn agent_message_edit(
    state: &AppState,
    session_id: &str,
    message_id: &str,
    text: String,
    attachment_ids: Vec<String>,
    undo_first: bool,
) -> Result<AgentRunStarted, AppError> {
    let (id, message, owner) = (session_id.to_owned(), message_id.to_owned(), state.clone());
    let user = blocking(state, move |state| {
        // Refused before anything is undone or truncated.
        ensure_model_usable(state, load_session(state, &id)?.target.as_ref())?;
        let parts = user_parts(state, &text, &attachment_ids)?;
        if undo_first {
            // A message that cannot be edited must not cost the user their file changes.
            super::sessions::validate_user_parts(&parts)?;
            let boundary = agent::get_agent_message(&*state.db().conn()?, &id, &message)?
                .ok_or_else(|| AppError::not_found(format!("message {message} not found")))?
                .is_turn_boundary();
            if !boundary {
                return Err(AppError::validation(
                    "only a message you wrote that opens a turn can be edited",
                ));
            }
            undo_before_truncation(state, &id, &message)?;
        }
        agent_message_prepare_edit(&owner, &id, &message, parts)
    })
    .await??;
    launch_stored(state, session_id, user).await
}

/// Retry: deletes every message after the user message that opened the turn of `message_id` and
/// starts the run that answers it again. With `undo_first` the turn's pending file changes are
/// undone first; an undo that stops at a changed file leaves the chat untouched.
///
/// # Errors
/// As [`agent_message_prepare_retry`] and [`agent_run_start`]; [`AppError::Conflict`]
/// when an undo stops at a changed file.
pub async fn agent_message_retry(
    state: &AppState,
    session_id: &str,
    message_id: &str,
    undo_first: bool,
) -> Result<AgentRunStarted, AppError> {
    let (id, message, owner) = (session_id.to_owned(), message_id.to_owned(), state.clone());
    let user = blocking(state, move |state| {
        ensure_model_usable(state, load_session(state, &id)?.target.as_ref())?;
        if undo_first {
            undo_before_truncation(state, &id, &message)?;
        }
        agent_message_prepare_retry(&owner, &id, &message)
    })
    .await??;
    launch_stored(state, session_id, user).await
}

/// Starts the run for a message `prepare_*` stored. The truncation stays when the start fails
/// (a race the prepare checks did not see): the chat ends on that message and can be retried.
async fn launch_stored(
    state: &AppState,
    session_id: &str,
    user: AgentMessage,
) -> Result<AgentRunStarted, AppError> {
    super::board::session_seen(state, session_id).await;
    launch(state, session_id, Turn::Stored(Box::new(user)), None).await
}

/// Subscribes `sink` to a run's events or a chat's runs; see [`spanbay_agent::agent::registry`]. A chat
/// subscription clears the chat's unseen-failure mark.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown or expired run; see `RunRegistry::subscribe`.
pub fn agent_run_subscribe(
    state: &AppState,
    target: &AgentSubscribeTarget,
    from_seq: Option<u64>,
    sink: Arc<dyn EventSink<AgentEnvelope>>,
) -> Result<u64, AppError> {
    let id = state.agent.runs.subscribe(target, from_seq, sink)?;
    super::board::target_seen(state, target);
    state.agent.publish_attention();
    Ok(id)
}

/// Ends a subscription; returns whether it existed.
pub fn agent_run_unsubscribe(state: &AppState, subscription_id: u64) -> bool {
    let existed = state.agent.runs.unsubscribe(subscription_id);
    state.agent.publish_attention();
    existed
}

/// Subscribes `sink` to the attention snapshots; `from_seq: None` replays the latest one.
///
/// # Errors
/// [`AppError::Conflict`] when the hub has too many subscribers.
pub fn agent_attention_subscribe(
    state: &AppState,
    from_seq: Option<u64>,
    sink: Arc<dyn EventSink<Sequenced<spanbay_agent::agent::attention::AgentAttention>>>,
) -> Result<u64, AppError> {
    super::board::ensure_seeded(state);
    let hub = &state.agent.attention_hub;
    let from = from_seq.unwrap_or_else(|| hub.last_seq().saturating_sub(1));
    hub.subscribe(Some(from), sink)
}

/// Stops a run (and its sub-agents); `false` when the run is unknown or already ended. The run
/// ends `Cancelled`: open tool calls are answered, shell commands are killed with their process
/// groups, a pending approval or cost pause is released. A run board's root run stops its
/// board: its nodes go back to pending and the board is paused (Resume continues it).
pub fn agent_run_stop(state: &AppState, run_id: &str) -> bool {
    let Some(run) = state
        .agent
        .runs
        .get(run_id)
        .filter(|run| run.status().is_active())
    else {
        return false;
    };
    cancel(state, &run);
    true
}

/// Stops every active top-level run (run boards are paused); returns how many were stopped.
pub fn agent_run_stop_all(state: &AppState) -> u32 {
    let mut stopped = 0;
    for run in state.agent.runs.active_runs() {
        if run.kind != AgentRunKind::Subagent && run.status().is_active() {
            cancel(state, &run);
            stopped += 1;
        }
    }
    stopped
}

/// Cancels `run`; a board root's scheduler then pauses its board and ends the root once the
/// nodes drained, so it is woken now (no node may be running to wake it).
fn cancel(state: &AppState, run: &ActiveRun) {
    run.cancel.cancel();
    if run.is_board_root() {
        super::board_scheduler::kick(state, &run.session_id);
    }
}

/// Sends a message into a running turn: it is stored as a steer message at the next step boundary
/// and the calls still waiting for approval are superseded, except a board node's: its approval
/// stays pending and the message goes with its next step (D-398). `false` when the run is
/// unknown, ended or a background run.
///
/// # Errors
/// [`AppError::Validation`] for a blank message or an attachment the model cannot take.
pub fn agent_run_steer(
    state: &AppState,
    run_id: &str,
    text: &str,
    attachment_ids: &[String],
    skills: Vec<String>,
    contexts: &[ContextRef],
) -> Result<bool, AppError> {
    let parts = if contexts.is_empty() || !text.trim().is_empty() || !attachment_ids.is_empty() {
        user_parts(state, text, attachment_ids)?
    } else {
        Vec::new()
    };
    // A background run (a compaction, a board's root) has no conversation to steer.
    let Some(run) = state
        .agent
        .runs
        .get(run_id)
        .filter(|run| run.status().is_active() && run.kind != AgentRunKind::Background)
    else {
        return Ok(false);
    };
    let (context_parts, context_meta) = if contexts.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let session = load_session(state, &run.session_id)?;
        super::context_payload::context_parts(
            state,
            session.workspace_dir.as_deref(),
            session.spanbay_workspace_id.as_deref(),
            contexts,
            ContextUse::Mention,
        )?
    };
    let raw_contexts: Vec<serde_json::Value> = contexts
        .iter()
        .filter_map(|ctx| serde_json::to_value(ctx).ok())
        .collect();
    let board_mode = state.agent.board_mode(&run.session_id);
    // Stored first, so a steer the run has not taken yet outlives a restart (D-410).
    let stored_id = store_steer(
        state,
        &run,
        &QueuedContent {
            parts: parts.clone(),
            skills: skills.clone(),
            contexts: raw_contexts.clone(),
            board_mode,
        },
    )?;
    // Atomic check-and-push: if the run ended while contexts were read, refuse cleanly so the
    // caller keeps the draft instead of silently dropping it into a finished run.
    if run
        .try_push_steer(SteerMessage {
            parts,
            context_parts,
            context_meta,
            contexts: raw_contexts,
            skills,
            board_mode,
            stored_id: Some(stored_id.clone()),
        })
        .is_err()
    {
        let removed = forget_steer(state, &stored_id);
        // For a main run, `Some(false)` means `finish` already released this stored steer into
        // the chat's queue: report accepted so the caller does not restore a duplicate draft.
        if removed == Some(false) && run.kind == AgentRunKind::Main {
            queue_changed(state, &run.session_id);
            return Ok(true);
        }
        return Ok(false);
    }
    // A sub-agent waiting for an approval ends with the steer: it is stopped and the parent's
    // `task` call ends superseded, so the parent reads the new message. On a board the
    // approvals stay and the message goes with the next step (D-398).
    let on_board = state.agent.runs.under_board_root(&run);
    for child in state
        .agent
        .runs
        .active_runs()
        .into_iter()
        .filter(|_| !on_board)
    {
        if child.parent_run_id.as_deref() == Some(run_id)
            && child.status() == AgentRunStatus::WaitingApproval
        {
            if let Some(call_id) = child.summary().parent_call_id {
                run.mark_superseded(&call_id);
            }
            child.cancel.cancel();
        }
    }
    Ok(true)
}

/// Stores `content` as a steer of `run` that it has not taken yet; returns the row id.
///
/// # Errors
/// [`AppError::Database`] when it cannot be stored (the steer is then refused).
pub(super) fn store_steer(
    state: &AppState,
    run: &ActiveRun,
    content: &QueuedContent,
) -> Result<String, AppError> {
    Ok(state
        .db()
        .write(|tx| agent::push_steer(tx, &run.run_id, &run.session_id, content))?)
}

/// Removes the stored steer `id` that the run refused. Returns `Some(true)` when this call
/// deleted the row, `Some(false)` when the run's end already released or dropped it, or `None`
/// when the store write failed.
pub(super) fn forget_steer(state: &AppState, id: &str) -> Option<bool> {
    match state.db().write(|tx| agent::delete_steer(tx, id)) {
        Ok(deleted) => Some(deleted),
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.steer",
                &format!("could not remove a refused steer: {error}"),
            );
            None
        }
    }
}

/// Answers the cost-cap pause of a run: `proceed` runs on (the next pause comes one more cap
/// later), otherwise the run ends. `false` when the run is not paused.
pub fn agent_run_continue(state: &AppState, run_id: &str, proceed: bool) -> bool {
    let decision = if proceed {
        CostDecision::Continue
    } else {
        CostDecision::Stop
    };
    let gates = &state.agent.gates;
    gates
        .open_gate(run_id, GateKind::Cost)
        .is_some_and(|gate_id| gates.deliver(run_id, &gate_id, GateAnswer::Cost(decision)))
}

/// Lets a paused queue run on and starts its first message when the chat is idle; returns the
/// queue that remains.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat.
pub async fn agent_queue_resume(
    state: &AppState,
    session_id: &str,
) -> Result<Vec<QueuedTurn>, AppError> {
    let id = session_id.to_owned();
    blocking(state, move |state| load_session(state, &id).map(|_| ())).await??;
    state.agent.runs.resume_queue(session_id);
    if state.agent.runs.active_for_session(session_id).is_none() {
        dispatch_next(state, session_id).await;
    } else {
        // The run's stream shows that the queue is no longer paused.
        let id = session_id.to_owned();
        blocking(state, move |state| queue_changed(state, &id)).await?;
    }
    let id = session_id.to_owned();
    blocking(state, move |state| {
        Ok(agent::list_queue(&*state.db().conn()?, &id)?)
    })
    .await?
}

/// Starts the chat's next queued message unless the queue is paused or empty or the chat is
/// answering. A chat no model can answer keeps its message queued; a start that fails puts the
/// message back. Both pause the queue, so nothing is lost. One dispatch of a chat runs at a time;
/// a dispatch asked for meanwhile makes it pass once more.
///
/// Boxed: a run's end starts the next run, and the box is what lets the compiler see that the
/// recursive chain is `Send`.
pub(super) fn dispatch_next(state: &AppState, session_id: &str) -> BoxFuture<'static, ()> {
    let (state, session_id) = (state.clone(), session_id.to_owned());
    Box::pin(async move {
        let Some(claim) = state.agent.runs.try_begin_dispatch(&session_id) else {
            return;
        };
        loop {
            dispatch_once(&state, &session_id).await;
            if !claim.again() {
                break;
            }
        }
    })
}

/// One pass of [`dispatch_next`] under the chat's dispatch claim.
async fn dispatch_once(state: &AppState, session_id: &str) {
    if state.agent.runs.queue_paused(session_id)
        || state.agent.runs.active_for_session(session_id).is_some()
    {
        return;
    }
    let id = session_id.to_owned();
    let popped = blocking(state, move |state| -> Result<_, AppError> {
        if agent::list_queue(&*state.db().conn()?, &id)?.is_empty() {
            return Ok(None);
        }
        // Refused before the message leaves the queue.
        ensure_model_usable(state, load_session(state, &id)?.target.as_ref())?;
        Ok(state.db().write(|tx| agent::pop_queue_front(tx, &id))?)
    })
    .await
    .and_then(|popped| popped);
    let turn = match popped {
        Ok(Some(turn)) => turn,
        Ok(None) => return,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.queue",
                &format!("the queue of {session_id} waits: {error}"),
            );
            state.agent.runs.pause_queue(session_id);
            return;
        }
    };
    let content = QueuedContent {
        parts: turn.parts,
        skills: turn.skills,
        contexts: turn.contexts,
        board_mode: turn.board_mode,
    };
    let (owner, sid, queued) = (state.clone(), session_id.to_owned(), content.clone());
    let resolved = blocking(state, move |_| {
        let (ctx_parts, ctx_meta) = queued_context_parts(&owner, &sid, &queued)?;
        let mut parts = queued.parts;
        parts.extend(ctx_parts);
        Ok::<_, AppError>((parts, ctx_meta))
    })
    .await
    .and_then(|res| res);
    let started = match resolved {
        Ok((parts, contexts)) => {
            let skills = content.skills.clone();
            // The turn runs with the board switch it was queued with.
            launch(
                state,
                session_id,
                Turn::New {
                    parts,
                    skills,
                    contexts,
                    bind: None,
                },
                Some(content.board_mode),
            )
            .await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = started {
        spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Warn,
            "agent.queue",
            &format!("a queued message of {session_id} did not start: {error}"),
        );
        requeue_front(state, session_id, content).await;
    }
}

/// Expands the `ContextRef`s of a queued message against the session's bound workspace/folder,
/// returning the `<context>` parts and their structural metadata (separate from `content.parts`).
pub(super) fn queued_context_parts(
    state: &AppState,
    session_id: &str,
    content: &QueuedContent,
) -> Result<(Vec<HubPart>, Vec<MessageContextRef>), AppError> {
    if content.contexts.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut contexts = Vec::with_capacity(content.contexts.len());
    for (index, value) in content.contexts.iter().enumerate() {
        match serde_json::from_value::<ContextRef>(value.clone()) {
            Ok(reference) => contexts.push(reference),
            Err(error) => {
                spanbay_base::logging::log_line(
                    spanbay_base::logging::LogLevel::Error,
                    "agent.queue",
                    &format!(
                        "corrupt queued ContextRef at index {index} for session {session_id}: {error}"
                    ),
                );
                return Err(AppError::validation(format!(
                    "Queued context attachment #{index} is invalid and could not be decoded: {error}"
                )));
            }
        }
    }
    let session = load_session(state, session_id)?;
    super::context_payload::context_parts(
        state,
        session.workspace_dir.as_deref(),
        session.spanbay_workspace_id.as_deref(),
        &contexts,
        ContextUse::Mention,
    )
}

/// The parts a queued message is sent with: its own, then the objects it mentions, read now.
#[cfg(test)]
pub(super) fn queued_parts(
    state: &AppState,
    session_id: &str,
    content: &QueuedContent,
) -> Result<Vec<HubPart>, AppError> {
    let (ctx_parts, _) = queued_context_parts(state, session_id, content)?;
    let mut parts = content.parts.clone();
    parts.extend(ctx_parts);
    Ok(parts)
}

/// Puts `content` back at the front of the chat's queue and pauses it: a start that failed, or a
/// steer the run ended before taking, waits for the user instead of being lost or sent on its own.
pub(super) async fn requeue_front(state: &AppState, session_id: &str, content: QueuedContent) {
    let id = session_id.to_owned();
    let stored = blocking(state, move |state| {
        state
            .db()
            .write(|tx| agent::requeue_front(tx, &id, &content))
            .map_err(AppError::from)
    })
    .await
    .and_then(|stored| stored);
    if let Err(error) = stored {
        spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Error,
            "agent.queue",
            &format!(
                "a message of {session_id}'s queue was lost: it could not be put back: {error}"
            ),
        );
    }
    state.agent.runs.pause_queue(session_id);
}

/// The chat's queue, for the `QueuedUpdated` event.
fn queue_of(
    state: &AppState,
    session_id: &str,
) -> Result<Vec<QueuedTurn>, spanbay_store::StorageError> {
    let conn = state.db().conn()?;
    agent::list_queue(&conn, session_id)
}

/// The chat's queue changed (a message added, edited, removed, moved or cleared): tells the
/// subscribers of the chat's current run. Call it with the store released. A chat with no run has
/// no stream; its next read of the queue shows the change.
pub fn queue_changed(state: &AppState, session_id: &str) {
    if let Some(run) = state.agent.runs.active_for_session(session_id) {
        let queued = match queue_of(state, session_id) {
            Ok(queued) => queued,
            Err(error) => {
                spanbay_base::logging::log_line(
                    spanbay_base::logging::LogLevel::Warn,
                    "agent.queue",
                    &format!("could not read queue for session {session_id}: {error}"),
                );
                return;
            }
        };
        run.emit(AgentEvent::QueuedUpdated {
            session_id: session_id.to_owned(),
            queued,
            paused: state.agent.runs.queue_paused(session_id),
        });
    }
}

/// Everything a run needs besides the loop, built once at its start.
pub(super) struct Prepared {
    pub(super) host: ServiceHost,
    pub(super) input: RunInput,
    pub(super) connecting: Vec<String>,
    pub(super) skills_undelivered: Vec<SkillUndelivered>,
    pub(super) queued: Vec<QueuedTurn>,
}

/// Resolves the model, the tools and the prompt of a run for `session`; `role` says whether the
/// chat's own agent or a `task` sub-agent runs (it changes the tools and the prompt).
#[expect(
    clippy::too_many_arguments,
    reason = "each caller passes its own run pieces; a struct would only rename them"
)]
pub(super) async fn prepare(
    state: &AppState,
    run: &Arc<ActiveRun>,
    session: &AgentSession,
    slot: Option<spanbay_agent::agent::registry::SlotGuard>,
    role: Role,
    model: ModelInfo,
    attached_skills: &[String],
    resume: Option<Resume>,
) -> Result<Prepared, AppError> {
    let (intro, host_resume) = resume.map_or((None, HostResume::default()), |resume| {
        (resume.intro, resume.host)
    });
    let target = session
        .target
        .clone()
        .ok_or_else(super::sessions::no_model)?;
    let settings = state.settings();
    let mut resolved = resolve(state, session, &model, role, true).await;
    // A git branch switch outside the app since the last run voids the read-before-write record.
    if state
        .agent
        .read_hashes
        .note_branch(&session.id, resolved.branch.as_deref())
    {
        state.agent.read_hashes.forget_reads(&session.id);
    }
    let connecting = resolved.connecting.clone();
    let skills = std::mem::take(&mut resolved.skills);
    let names = attached_skills.to_owned();
    let session_id = session.id.clone();
    let (skills, skills_undelivered, queued) = blocking(state, move |state| {
        let skills_undelivered = super::resolve::undelivered_skills(&skills, &names);
        let queued = if role == Role::Main {
            queue_of(state, &session_id)?
        } else {
            Vec::new()
        };
        Ok::<_, AppError>((skills, skills_undelivered, queued))
    })
    .await??;
    resolved.skills = skills;
    let summarizer = super::roles::summarizer(state).await;
    let agent = &settings.ai.agent;
    let input = RunInput {
        target: chat_target(&target, &agent.fallbacks, run),
        model_label: target.label(),
        system: Some(resolved.system.clone()),
        tools: resolved.specs.clone(),
        native_web_search: resolved.native_web_search,
        reasoning: session.reasoning_effort,
        // A resumed run has the steps its interrupted runs left (at least one, to sum up).
        max_iterations: agent
            .max_tool_iterations
            .saturating_sub(run.steps_before())
            .max(1),
        compaction: CompactionPolicy {
            auto: agent.auto_compact,
            threshold_pct: agent.compact_threshold_pct,
            keep_turns: usize::from(agent.keep_recent_turns),
        },
        cost_caps: cost_caps(&settings),
        model: model.clone(),
        wrap_up_last_step: agent.wrap_up_last_step,
        prompt_cache: (agent.prompt_cache != spanbay_model::settings::PromptCacheMode::Off).then(
            || match (&session.parent_session_id, role) {
                // Parallel sub-agents of the same kind share a stable cache key so their identical
                // system prompt + tool definitions hit provider KV prompt caches.
                (Some(parent_id), Role::Subagent(kind)) => {
                    let tag = match kind {
                        crate::agent_tools::subagent::SubagentKind::Explore => "explore",
                        crate::agent_tools::subagent::SubagentKind::General => "general",
                    };
                    format!("{parent_id}:sub:{tag}")
                }
                (Some(parent_id), Role::Node(function)) => {
                    format!("{parent_id}:node:{function:?}")
                }
                _ => session.id.clone(),
            },
        ),
        max_run_tokens: agent.max_run_tokens,
        summarizer,
        resume: intro,
    };
    let host = ServiceHost::new(HostParts {
        state: state.clone(),
        run: Arc::clone(run),
        session: session.clone(),
        settings,
        resolved,
        role,
        model_label: target.label(),
        model,
        slot,
        resume: host_resume,
    });
    Ok(Prepared {
        host,
        input,
        connecting,
        skills_undelivered,
        queued,
    })
}

/// Ends a run: final status in the row, the queue's fate, the one terminal event, the registry.
pub(super) async fn finish(
    state: &AppState,
    run: &Arc<ActiveRun>,
    outcome: Result<AgentRunResult, AppError>,
) {
    // A run the app's quit stopped is interrupted, not cancelled: what it waited on and the
    // steers it did not take stay for a resume (D-410).
    let suspended = run.is_suspending() && matches!(&outcome, Err(error) if error.is_cancelled());
    let (status, stop_reason, error) = match &outcome {
        _ if suspended => (
            AgentRunStatus::Interrupted,
            "interrupted",
            Some((
                "interrupted".to_owned(),
                "The app quit while the run was going.".to_owned(),
            )),
        ),
        Ok(result) if result.stop_reason == AgentStopReason::CostLimit => (
            AgentRunStatus::Cancelled,
            result.stop_reason.as_str(),
            Some((
                spanbay_model::agent::CANCELLED_ERROR_KIND.to_owned(),
                "Stopped at the cost limit".to_owned(),
            )),
        ),
        Ok(result) => (AgentRunStatus::Completed, result.stop_reason.as_str(), None),
        Err(error) if error.is_cancelled() => (
            AgentRunStatus::Cancelled,
            "cancelled",
            Some((error_kind_name(error), error.message().to_owned())),
        ),
        Err(error) => (
            AgentRunStatus::Failed,
            "failed",
            Some((error_kind_name(error), error.message().to_owned())),
        ),
    };
    let failure = run.take_failure();
    let summary = run.update(|summary| {
        summary.status = status;
        summary.finished_at_ms = Some(time::now_ms());
        summary.stop_reason = Some(stop_reason.to_owned());
        summary.failure.clone_from(&failure);
        if let Some((kind, message)) = &error {
            summary.error_kind = Some(kind.clone());
            summary.error = Some(message.clone());
        }
    });
    let main = run.kind == AgentRunKind::Main;
    let held = matches!(&outcome, Ok(result) if result.stop_reason.pauses_queue());
    let pause_queue = main && (status != AgentRunStatus::Completed || held);
    let message_end = outcome
        .as_ref()
        .ok()
        .filter(|result| !result.message_id.is_empty())
        .map(|result| (result.message_id.clone(), result.stop_reason));
    // Close the steer queue before persisting so no late steer can miss the drain. The steers
    // it did not take are the stored ones (`agent_steers`), handled below.
    let _ = run.close_and_take_steer();
    let session_id = run.session_id.clone();
    let (awake_ms, flagged, counters) = (run.awake_ms(), run.approval_timed_out(), run.counters());
    let persisted = blocking(state, move |state| {
        let store = state.db().conn()?;
        let (queued, dismissed_children) =
            spanbay_store::write(&store, |tx| -> Result<(Vec<QueuedTurn>, usize), AppError> {
                agent::update_agent_run(tx, &summary)?;
                if let Some((message_id, reason)) = &message_end {
                    agent::set_message_stop_reason(tx, message_id, *reason)?;
                }
                agent::set_agent_run_extras(tx, &summary.run_id, None, awake_ms, flagged)?;
                agent::set_run_counters(tx, &summary.run_id, &counters)?;
                let mut dismissed_children = 0;
                if !suspended {
                    // Keep the original parts and refs, not the expanded context payload.
                    if main {
                        agent::release_steers(tx, &summary.run_id)?;
                        // Any resumable child of an ancestor run that this resumed run never took
                        // up cannot be answered after the parent chain ends.
                        if counters.resumes > 0 {
                            dismissed_children =
                                super::resume::dismiss_chain_children(tx, &summary.run_id)?;
                        }
                    } else {
                        agent::drop_steers(tx, &summary.run_id)?;
                    }
                    agent::close_run_gates(tx, &summary.run_id)?;
                }
                let queued = if pause_queue {
                    agent::list_queue(tx, &session_id)?
                } else {
                    Vec::new()
                };
                Ok((queued, dismissed_children))
            })?;
        if dismissed_children > 0 {
            state.agent.refresh_restored_gates(&store);
        }
        Ok::<_, AppError>(queued)
    })
    .await;
    match persisted {
        Ok(Ok(queued)) if !queued.is_empty() => {
            state.agent.runs.pause_queue(&run.session_id);
            run.emit(AgentEvent::QueuedUpdated {
                session_id: run.session_id.clone(),
                queued,
                paused: true,
            });
        }
        Ok(Ok(_)) => {}
        Ok(Err(error)) | Err(error) => spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Error,
            "agent.run",
            &format!("could not persist run completion: {error}"),
        ),
    }
    let final_summary = run.summary();
    if let Some((kind, message)) = &error {
        run.emit(AgentEvent::Error {
            run_id: run.run_id.clone(),
            error_kind: kind.clone(),
            message: message.clone(),
            failure: final_summary.failure.clone(),
        });
    } else if let Ok(result) = &outcome {
        run.emit(AgentEvent::Done {
            run: Box::new(final_summary),
            stop_reason: result.stop_reason,
        });
    }
    state.agent.runs.finish(&run.run_id);
    if main {
        record_end(state, run, status).await;
    }
    state.agent.publish_attention();
    if main && status == AgentRunStatus::Completed && !held && !run.handed_over() {
        dispatch_next(state, &run.session_id).await;
    }
}

/// Notes that a top-level run ended: the away-from-app signal and, unless the user watches the
/// chat, the "Review" mark that lasts until the chat is opened.
async fn record_end(state: &AppState, run: &Arc<ActiveRun>, status: AgentRunStatus) {
    state.agent.runs.push_finished(FinishedRun {
        run_id: run.run_id.clone(),
        session_id: run.session_id.clone(),
        status,
        duration_ms: run.awake_ms(),
        finished_at_ms: time::now_ms(),
    });
    if state.agent.runs.watchers(&run.session_id) == 0 {
        state.agent.runs.mark_unseen(&run.run_id, &run.session_id);
    } else {
        let id = run.run_id.clone();
        let _ = blocking(state, move |state| {
            state
                .db()
                .write(|tx| agent::mark_agent_run_seen(tx, &id, time::now_ms()))
        })
        .await;
    }
}

/// Summarises the chat's older history now. The run is a `Background` run of its own:
/// it appears in the run list and its events (`RunStarted`, `ContextCompacted`, `Done`) stream to
/// subscribers. Returns its final summary.
///
/// # Errors
/// [`AppError::Conflict`] while the chat has an active run, [`AppError::Validation`] when there
/// is nothing older to summarise, the summarising call's error otherwise.
pub async fn agent_context_compact(
    state: &AppState,
    session_id: &str,
) -> Result<AgentRunSummary, AppError> {
    let id = session_id.to_owned();
    let (run, session) = blocking(state, move |state| {
        let session = load_session(state, &id)?;
        let target = session
            .target
            .clone()
            .ok_or_else(super::sessions::no_model)?;
        let mut summary = initial_summary(&id, AgentRunKind::Background, &target);
        summary.status = AgentRunStatus::Running;
        let run = ActiveRun::new(summary, CancelToken::new());
        state.agent.runs.register(&run)?;
        if let Err(error) = state
            .db()
            .write(|tx| agent::insert_agent_run(tx, &run.summary()))
        {
            state.agent.runs.discard(&run.run_id);
            return Err(AppError::from(error));
        }
        Ok((run, session))
    })
    .await??;
    run.emit(AgentEvent::RunStarted {
        run: Box::new(run.summary()),
    });
    state.agent.publish_attention();
    let outcome = compact_now(state, &run, &session).await;
    let result = outcome.map(|compacted| AgentRunResult {
        message_id: compacted.summary_message_id,
        stop_reason: AgentStopReason::Completed,
        iterations: 0,
        usage: spanbay_llm::llm::hub::HubUsage::default(),
    });
    let failure = result.as_ref().err().cloned();
    finish(state, &run, result).await;
    failure.map_or_else(|| Ok(run.summary()), Err)
}

async fn compact_now(
    state: &AppState,
    run: &Arc<ActiveRun>,
    session: &AgentSession,
) -> Result<compaction::Compacted, AppError> {
    let target = session
        .target
        .clone()
        .ok_or_else(super::sessions::no_model)?;
    let settings = state.settings();
    let model = resolve_model(state, &target).await;
    let summarizer = super::roles::summarizer(state).await;
    let agent = &settings.ai.agent;
    // A compaction request carries no tools and no prompt of its own.
    let input = RunInput {
        target: chat_target(&target, &agent.fallbacks, run),
        model_label: target.label(),
        system: None,
        tools: Vec::new(),
        native_web_search: false,
        reasoning: None,
        max_iterations: 1,
        compaction: CompactionPolicy {
            auto: false,
            threshold_pct: agent.compact_threshold_pct,
            keep_turns: usize::from(agent.keep_recent_turns),
        },
        cost_caps: Vec::new(),
        model: model.clone(),
        wrap_up_last_step: false,
        prompt_cache: None,
        max_run_tokens: None,
        summarizer,
        resume: None,
    };
    let host = ServiceHost::new(HostParts {
        state: state.clone(),
        run: Arc::clone(run),
        session: session.clone(),
        settings,
        // The skills too, or the summariser reads attached ones as unavailable.
        resolved: Resolved {
            skills: super::resolve::session_skills(state, session).await,
            ..Resolved::default()
        },
        role: Role::Main,
        model_label: target.label(),
        model,
        slot: None,
        resume: HostResume::default(),
    });
    let entries = host.load_history().await?;
    compaction::compact(
        &state.llm_client().for_session(&session.id),
        &host,
        &input,
        &entries,
        &run.cancel,
    )
    .await?
    .ok_or_else(|| AppError::validation("There is nothing older to summarise yet"))
}
