//! Session use-cases: create, read (paged), list, update, tombstone delete and restore, search,
//! export, and the message-list edits (delete message, prepare edit, prepare retry).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use spanbay_agent::agent::prompt::MAX_CHAT_INSTRUCTION_CHARS;
use spanbay_app::app::ensure_workspace_exists;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_base::platform::normalize_display_path;
use spanbay_base::time;
use spanbay_llm::llm::hub::{
    HubCitation, HubDocument, HubDocumentSource, HubImage, HubPart, HubUsage,
};
#[cfg(test)]
use spanbay_model::agent::MessageDeletion;
use spanbay_model::agent::{
    AgentExportFormat, AgentMessage, AgentMessageMeta, AgentMessageWindow, AgentRole,
    AgentRunSummary, AgentSession, AgentSessionDetail, AgentSessionFilter, AgentSessionInput,
    AgentSessionPage, AgentSessionPatch, AgentTodoItem, AgentTodoStatus, LiveRunSnapshot,
    ReasoningEffort, SessionSearchHit,
};
use spanbay_model::settings::{ReasoningEffortOrAuto, ToolApproval};
use spanbay_model::{EnvironmentId, WorkspaceId};
use spanbay_store::{agent, agent::SpanBayBinding, workspace, write};

use crate::agent_tools::todo::{MAX_CONTENT_CHARS, MAX_TODOS};

/// Title of a session before its first message names it.
pub(super) const DEFAULT_TITLE: &str = "New chat";

/// Longest title.
const MAX_TITLE_CHARS: usize = 120;

/// Turns per page when the caller names no limit.
const DEFAULT_PAGE_TURNS: u32 = 50;
/// Most turns per page.
const MAX_PAGE_TURNS: u32 = 500;
/// Most runs a detail or an export lists.
const MAX_RUNS: u32 = 500;
/// Hits a search returns when the caller names no limit: the command palette shows 20.
const DEFAULT_SEARCH_HITS: u32 = 20;

/// Most tool or skill names a session can switch off.
const MAX_SWITCHES: usize = 256;
/// Most attachments one message carries.
const MAX_ATTACHMENTS: usize = 10;

fn clean_title(title: &str) -> String {
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
    if title.is_empty() {
        DEFAULT_TITLE.to_owned()
    } else {
        title
    }
}

fn validate_names(field: &str, names: &[String]) -> Result<(), AppError> {
    if names.len() > MAX_SWITCHES || names.iter().any(|name| name.trim().is_empty()) {
        return Err(AppError::validation(format!(
            "{field} must hold at most {MAX_SWITCHES} non-blank names"
        )));
    }
    Ok(())
}

fn validate_todos(todos: &[AgentTodoItem]) -> Result<(), AppError> {
    let mut ids = HashSet::new();
    if todos.len() > MAX_TODOS
        || todos.iter().any(|todo| {
            todo.id.trim().is_empty()
                || todo.content.trim().is_empty()
                || todo.content.chars().count() > MAX_CONTENT_CHARS
                || !ids.insert(todo.id.as_str())
        })
    {
        return Err(AppError::validation(format!(
            "todos must hold at most {MAX_TODOS} tasks with unique ids and \
             1 to {MAX_CONTENT_CHARS} characters of text"
        )));
    }
    Ok(())
}

/// What a user message may hold: text, and attachments as references (a message never
/// stores base64), at most [`MAX_ATTACHMENTS`] of them, and something to say.
pub(super) fn validate_user_parts(parts: &[HubPart]) -> Result<(), AppError> {
    validate_user_parts_with_contexts(parts, false)
}

/// Same as [`validate_user_parts`], allowing empty `parts` when the turn carries context mentions.
pub(super) fn validate_user_parts_with_contexts(
    parts: &[HubPart],
    has_contexts: bool,
) -> Result<(), AppError> {
    let mut attachments = 0;
    let mut has_text = false;
    for part in parts {
        match part {
            HubPart::Text { text, .. } => has_text |= !text.trim().is_empty(),
            HubPart::Image {
                image: HubImage::AttachmentRef { .. },
                ..
            }
            | HubPart::Document {
                document:
                    HubDocument {
                        source: HubDocumentSource::AttachmentRef { .. },
                        ..
                    },
            } => attachments += 1,
            _ => {
                return Err(AppError::validation(
                    "a message holds text and attachment references only",
                ));
            }
        }
    }
    if attachments > MAX_ATTACHMENTS {
        return Err(AppError::validation(format!(
            "a message holds at most {MAX_ATTACHMENTS} attachments"
        )));
    }
    if !has_text && attachments == 0 && !has_contexts {
        return Err(AppError::validation("the message cannot be blank"));
    }
    Ok(())
}

/// The canonical form of a session's folder: absolute, existing and a directory. It is what is
/// stored, so every later comparison with the folder a tool resolves is a string comparison.
pub(super) fn canonical_workspace_dir(
    dir: &str,
    data_root: Option<&Path>,
) -> Result<String, AppError> {
    let path = Path::new(dir);
    if !path.is_absolute() {
        return Err(AppError::validation(format!(
            "workspace_dir must be an absolute path, got {dir}"
        )));
    }
    let canonical = std::fs::canonicalize(path).map_err(|error| {
        AppError::validation(format!("workspace_dir {dir} cannot be used: {error}"))
    })?;
    if !canonical.is_dir() {
        return Err(AppError::validation(format!(
            "workspace_dir {dir} is not a folder"
        )));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    spanbay_agent_policy::path_guard::check_workspace(&canonical, home.as_deref(), data_root)?;
    Ok(normalize_display_path(&canonical))
}

/// `None` for an absent or blank folder, else its canonical form.
fn optional_workspace_dir(
    dir: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Option<String>, AppError> {
    dir.filter(|dir| !dir.trim().is_empty())
        .map(|dir| canonical_workspace_dir(dir, data_root))
        .transpose()
}

/// The chat's own instructions: blank is `None` (the core's prompt alone).
///
/// # Errors
/// [`AppError::Validation`] when the trimmed text is longer than the prompt takes
/// ([`MAX_CHAT_INSTRUCTION_CHARS`]), so none of it is cut silently.
fn clean_instructions(text: Option<String>) -> Result<Option<String>, AppError> {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    if text.trim().chars().count() > MAX_CHAT_INSTRUCTION_CHARS {
        return Err(AppError::validation(format!(
            "Chat instructions can be at most {MAX_CHAT_INSTRUCTION_CHARS} characters"
        )));
    }
    Ok(Some(text))
}

fn effort_from_setting(effort: ReasoningEffortOrAuto) -> Option<ReasoningEffort> {
    match effort {
        ReasoningEffortOrAuto::Auto => None,
        ReasoningEffortOrAuto::Minimal => Some(ReasoningEffort::Minimal),
        ReasoningEffortOrAuto::Low => Some(ReasoningEffort::Low),
        ReasoningEffortOrAuto::Medium => Some(ReasoningEffort::Medium),
        ReasoningEffortOrAuto::High => Some(ReasoningEffort::High),
        ReasoningEffortOrAuto::Max => Some(ReasoningEffort::Max),
    }
}

/// The error of a chat that needs a model when none is set up.
pub(super) fn no_model() -> AppError {
    AppError::validation("Choose a model for this chat first: no model is set up yet")
        .coded(spanbay_base::error::ErrorCode::NoModel, None)
}

/// Refuses a turn no model can answer now: the chat has no model, or its model (a named one with
/// the main fallback chain) plans to nothing routable — a deleted or disabled provider or model,
/// or a provider without an enabled key. Only `NoTarget` passes: the router raises it solely
/// when a routable provider's enabled keys all have an open circuit (they recover on their own).
/// Blocking (a snapshot rebuild after a configuration write borrows its own connection): call it
/// on the blocking pool while no connection is borrowed.
pub(super) fn ensure_model_usable(
    state: &AppState,
    target: Option<&spanbay_model::agent::AgentTarget>,
) -> Result<(), AppError> {
    use spanbay_llm::llm::key_book::KeyBook;
    use spanbay_llm::llm::router::{PlanError, RequestNeeds};
    use spanbay_model::agent::AgentTarget;
    let target = target.ok_or_else(no_model)?;
    let snapshot = state.llm().snapshot_blocking()?;
    let (needs, health, keys) = (RequestNeeds::default(), &state.llm().health, KeyBook::new());
    let planned = match target {
        AgentTarget::Named { name } => snapshot.plan_with_fallbacks(
            name,
            &state.settings().ai.agent.fallbacks.main,
            &needs,
            health,
            &keys,
        ),
        AgentTarget::Pinned {
            provider_id,
            key_id,
            model,
        } => snapshot
            .plan_pinned_explained(provider_id, key_id.as_deref(), model, &needs, health, &keys)
            .map_err(|failure| failure.error),
    };
    match planned {
        Ok(_) | Err(PlanError::NoTarget { .. }) => Ok(()),
        Err(error) => Err(AppError::validation(format!(
            "Choose another model for this chat: {}",
            error.answer().message
        ))
        .coded(spanbay_base::error::ErrorCode::NoModel, None)),
    }
}

/// The model of the newest chat that has one.
fn newest_target(state: &AppState) -> Result<Option<spanbay_model::agent::AgentTarget>, AppError> {
    let page =
        agent::list_agent_sessions(&*state.db().conn()?, &Default::default(), Some(20), None)?;
    Ok(page.sessions.into_iter().find_map(|session| session.target))
}

/// Whether `target` names a provider that a sync import brought in and the user has not reviewed
/// (C-S1): such a provider is not taken as the default target. Unreadable routing facts count as
/// reviewed; the run itself reports a broken target.
fn awaits_review(state: &AppState, target: &spanbay_model::agent::AgentTarget) -> bool {
    use spanbay_model::agent::AgentTarget;
    let Ok((snapshot, _)) = spanbay_app_state::settings_service::load_routing_facts(state) else {
        return false;
    };
    match target {
        AgentTarget::Named { name } => snapshot.awaiting_review(name).is_some(),
        AgentTarget::Pinned { provider_id, .. } => snapshot
            .providers
            .get(provider_id)
            .is_some_and(|provider| provider.review_pending_since_ms.is_some()),
    }
}

/// Creates a session; unset fields come from `ai.agent` (target, folder, reasoning effort,
/// permission mode). An explicit folder must exist; the settings' default folder is used only
/// while it still does. A SpanBay workspace named in `input` must exist: the chat acts there
/// from now on, whichever workspace is open later.
pub fn agent_session_create(
    state: &AppState,
    input: AgentSessionInput,
) -> Result<AgentSession, AppError> {
    let settings = state.settings();
    let defaults = &settings.ai.agent;
    let data_root = state.data_dirs().map(|dirs| dirs.root.as_path());
    let workspace_dir = match input.workspace_dir.as_deref() {
        Some(dir) => optional_workspace_dir(Some(dir), data_root)?,
        None => optional_workspace_dir(defaults.default_workspace.as_deref(), data_root)
            .ok()
            .flatten(),
    };
    let disabled_tools = input.disabled_tools.unwrap_or_default();
    validate_names("disabled_tools", &disabled_tools)?;
    let disabled_skills = input.disabled_skills.unwrap_or_default();
    validate_names("disabled_skills", &disabled_skills)?;
    if let Some(workspace_id) = &input.spanbay_workspace_id {
        ensure_workspace_exists(&*state.db().conn()?, workspace_id)?;
    }
    let target = match input.target.or_else(|| {
        defaults
            .default_target
            .clone()
            .filter(|target| !awaits_review(state, target))
    }) {
        Some(target) => Some(target),
        None => newest_target(state)?,
    };
    if input.require_model == Some(true) {
        ensure_model_usable(state, target.as_ref())?;
    }
    let now = time::now_ms();
    let session = AgentSession {
        id: prefixed_uuid("as"),
        title: clean_title(input.title.as_deref().unwrap_or_default()),
        target,
        workspace_dir,
        // Full access is never a default: a stored `auto_all` reads as Auto-approve reads.
        permission_mode: input
            .permission_mode
            .unwrap_or(match defaults.default_permission_mode {
                ToolApproval::AutoAll => ToolApproval::AutoReadOnly,
                mode => mode,
            }),
        reasoning_effort: input
            .reasoning_effort
            .or_else(|| effort_from_setting(defaults.default_effort)),
        disabled_tools,
        disabled_skills,
        web_enabled: input.web_enabled.unwrap_or(false),
        title_locked: input.title.as_deref().is_some_and(|t| !t.trim().is_empty()),
        pinned_at_ms: None,
        archived_at_ms: None,
        deleted_at_ms: None,
        last_message_id: None,
        parent_session_id: None,
        parent_run_id: None,
        todos: Vec::new(),
        total_usage: HubUsage::default(),
        total_cost_micro_usd: 0,
        last_context_tokens: 0,
        spanbay_workspace_id: input.spanbay_workspace_id,
        spanbay_environment_id: input.spanbay_environment_id,
        spanbay_workspace_name: None,
        notice: None,
        instructions: clean_instructions(input.instructions)?,
        created_at_ms: now,
        updated_at_ms: now,
    };
    state
        .db()
        .write(|tx| agent::save_agent_session(tx, &session))?;
    // Read back: the store fills the workspace name.
    live_session(&*state.db().conn()?, &session.id)
}

/// A live session; a tombstoned one is as good as gone for every use-case but restore.
pub(super) fn load_session(state: &AppState, id: &str) -> Result<AgentSession, AppError> {
    live_session(&*state.db().conn()?, id)
}

fn live_session(
    connection: &spanbay_store::DbConnection,
    id: &str,
) -> Result<AgentSession, AppError> {
    agent::get_agent_session(connection, id)?
        .filter(|session| session.deleted_at_ms.is_none())
        .ok_or_else(|| AppError::not_found(format!("chat session {id} not found")))
}

/// Links each message of `messages` to its attachments.
fn fill_attachments(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    messages: &mut [AgentMessage],
) -> Result<(), AppError> {
    let ids: Vec<String> = messages.iter().map(|message| message.id.clone()).collect();
    let mut by_message = agent::list_message_attachments(connection, &ids)?;
    // The blob of a cleared attachment is gone while its row stays.
    let blobs = super::attachments::store_for(state).ok();
    for message in messages {
        if let Some(mut attachments) = by_message.remove(&message.id) {
            for attachment in &mut attachments {
                attachment.removed = blobs
                    .as_ref()
                    .is_some_and(|store| !store.exists(&attachment.sha256));
            }
            message.attachments = attachments;
        }
    }
    Ok(())
}

/// How much of the chat one call returns: the newest turns, the turns before a
/// position, the turns after one, or the page around a given message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPageRequest {
    /// Turns before the message with this `seq` (scrolling up).
    pub before_seq: Option<i64>,
    /// Turns after the message with this `seq` (scrolling down from a page opened around a hit).
    pub after_seq: Option<i64>,
    /// The page around the turn that holds this message (opening a search hit).
    pub around_message_id: Option<String>,
    /// Turns per page; default 50, at most 500.
    pub limit: Option<u32>,
}

fn detail(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    session: AgentSession,
    window: AgentMessageWindow,
    live: Option<LiveRunSnapshot>,
) -> Result<AgentSessionDetail, AppError> {
    let mut messages = window.messages;
    fill_attachments(state, connection, &mut messages)?;
    let on_page: HashSet<&str> = messages.iter().map(|message| message.id.as_str()).collect();
    let tool_calls = agent::list_tool_calls(connection, &session.id)?
        .into_iter()
        .filter(|call| {
            call.message_id
                .as_deref()
                .is_some_and(|id| on_page.contains(id))
        })
        .collect();
    let runs = agent::list_session_chat_runs(connection, &session.id, MAX_RUNS)?;
    let queue_paused = state.agent.runs.queue_paused(&session.id).then_some(true);
    let plan_mode = state.agent.plan_active(&session.id).then_some(true);
    let cost_by_currency = agent::agent_session_cost_by_currency(connection, &session.id)?;
    Ok(AgentSessionDetail {
        session,
        messages,
        has_more: window.has_before,
        has_more_after: window.has_after,
        tool_calls,
        runs,
        live,
        queue_paused,
        cost_by_currency: (!cost_by_currency.is_empty()).then_some(cost_by_currency),
        plan_mode,
    })
}

fn newest_page(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    session: AgentSession,
) -> Result<AgentSessionDetail, AppError> {
    let (messages, has_before) =
        agent::list_messages_page(connection, &session.id, None, DEFAULT_PAGE_TURNS)?;
    detail(
        state,
        connection,
        session,
        AgentMessageWindow {
            messages,
            has_before,
            has_after: false,
        },
        // Callers refuse a chat that is answering.
        None,
    )
}

/// The live view of the chat's running top-level run (a sub-agent has a chat of its own).
fn live_run(state: &AppState, session_id: &str) -> Option<LiveRunSnapshot> {
    let run = state.agent.runs.active_for_session(session_id)?;
    run.parent_run_id.is_none().then(|| run.live_snapshot())
}

/// A session with one page of its messages, positional: by default the newest `limit` turns
/// (default 50, at most 500), oldest first, each message with its attachments; `before_seq` pages back, `after_seq` forward, and `around_message_id` opens
/// the page around the turn of a search hit in one call. `has_more` tells whether earlier turns
/// exist and `has_more_after` whether later ones do. `runs` lists the session's recent chat runs
/// (active, interrupted and ended, newest first, excluding background runs).
pub fn agent_session_get(
    state: &AppState,
    session_id: &str,
    request: AgentPageRequest,
) -> Result<AgentSessionDetail, AppError> {
    // Before any store read: a message stored after this point is announced by a later event.
    let live = live_run(state, session_id);
    let store = state.db().conn()?;
    let session = live_session(&store, session_id)?;
    let limit = request
        .limit
        .unwrap_or(DEFAULT_PAGE_TURNS)
        .clamp(1, MAX_PAGE_TURNS);
    if let Some(message_id) = &request.around_message_id {
        let window = agent::list_messages_around(&store, session_id, message_id, limit)?
            .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))?;
        return detail(state, &store, session, window, live);
    }
    if let Some(after_seq) = request.after_seq {
        let window = agent::list_messages_after(&store, session_id, after_seq, limit)?;
        return detail(state, &store, session, window, live);
    }
    let (messages, has_before) =
        agent::list_messages_page(&store, session_id, request.before_seq, limit)?;
    detail(
        state,
        &store,
        session,
        AgentMessageWindow {
            messages,
            has_before,
            has_after: false,
        },
        live,
    )
}

/// One page of session summaries, pinned first and then newest first; see
/// [`AgentSessionFilter`] for what narrows the list (none: every top-level session except
/// archived and deleted ones). Pass a page's `next_cursor` as `cursor` for the next.
pub fn agent_session_list(
    state: &AppState,
    filter: Option<AgentSessionFilter>,
    limit: Option<u32>,
    cursor: Option<String>,
) -> Result<AgentSessionPage, AppError> {
    Ok(agent::list_agent_sessions(
        &*state.db().conn()?,
        &filter.unwrap_or_default(),
        limit,
        cursor.as_deref(),
    )?)
}

/// Applies `patch` to a session: title (which locks automatic titling unless the patch says
/// otherwise), model, folder (an empty string unbinds), permission mode, reasoning effort, tool
/// and skill switches, web, own instructions (an empty string clears them), pin, archive and task
/// list. Everything is validated before anything is stored.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat, [`AppError::Validation`] for an invalid field,
/// [`AppError::Conflict`] for a different folder while the chat has an active run.
pub fn agent_session_update(
    state: &AppState,
    session_id: &str,
    patch: AgentSessionPatch,
) -> Result<AgentSession, AppError> {
    let mut session = load_session(state, session_id)?;
    if let Some(todos) = &patch.todos {
        validate_todos(todos)?;
    }
    if let Some(names) = &patch.disabled_tools {
        validate_names("disabled_tools", names)?;
    }
    if let Some(names) = &patch.disabled_skills {
        validate_names("disabled_skills", names)?;
    }
    let data_root = state.data_dirs().map(|dirs| dirs.root.as_path());
    let workspace_dir = patch
        .workspace_dir
        .as_deref()
        .map(|dir| optional_workspace_dir(Some(dir), data_root))
        .transpose()?;
    // A run resolves its paths against the folder it started with.
    if workspace_dir
        .as_ref()
        .is_some_and(|dir| *dir != session.workspace_dir)
        && has_active_chat_or_board_work(state, session_id)
    {
        return Err(AppError::conflict(
            "Stop this chat's run before changing its folder",
        ));
    }

    let now = time::now_ms();
    if let Some(title) = patch.title {
        session.title = clean_title(&title);
        session.title_locked = true;
    }
    if let Some(locked) = patch.title_locked {
        session.title_locked = locked;
    }
    if let Some(target) = patch.target {
        session.target = Some(target);
    }
    if let Some(workspace_dir) = workspace_dir {
        session.workspace_dir = workspace_dir;
    }
    if let Some(mode) = patch.permission_mode {
        session.permission_mode = mode;
    }
    if let Some(effort) = patch.reasoning_effort {
        session.reasoning_effort = effort;
    }
    if let Some(names) = patch.disabled_tools {
        session.disabled_tools = names;
    }
    if let Some(names) = patch.disabled_skills {
        session.disabled_skills = names;
    }
    if let Some(web) = patch.web_enabled {
        session.web_enabled = web;
    }
    if let Some(instructions) = patch.instructions {
        session.instructions = clean_instructions(Some(instructions))?;
    }
    if let Some(pinned) = patch.pinned {
        session.pinned_at_ms = pinned.then(|| session.pinned_at_ms.unwrap_or(now));
    }
    if let Some(archived) = patch.archived {
        session.archived_at_ms = archived.then(|| session.archived_at_ms.unwrap_or(now));
    }
    session.updated_at_ms = now;
    state.db().write(|tx| -> Result<(), AppError> {
        agent::save_agent_session(tx, &session)?;
        if let Some(todos) = &patch.todos {
            agent::save_session_todos(tx, session_id, todos)?;
        }
        Ok(())
    })?;
    if let Some(todos) = patch.todos {
        session.todos = todos;
    }
    Ok(session)
}

/// Deletes a session: a tombstone (`deleted_at_ms`) that hides it, its messages and its
/// sub-agent sessions from every use-case until [`agent_session_restore`] or the purge.
///
/// The chat's active run is cancelled first (its sub-agents with it) and its background shell
/// processes are killed; the rows themselves go at the startup purge, together with what lives
/// outside the database.
pub fn agent_session_delete(state: &AppState, session_id: &str) -> Result<(), AppError> {
    if state.db().write(|tx| {
        let now = time::now_ms();
        // A restored chat finds its board paused, not running with nothing behind it.
        agent::switch_board_status(
            tx,
            session_id,
            &[
                spanbay_model::agent::board::BoardStatus::Running,
                spanbay_model::agent::board::BoardStatus::Attention,
            ],
            spanbay_model::agent::board::BoardStatus::Paused,
            now,
        )?;
        state.agent.cancel_and_soft_delete(tx, session_id, now)
    })? {
        // The board's nodes stop with the chat; its rows go when the chat is purged.
        super::board_scheduler::stop_live(state, session_id);
        Ok(())
    } else {
        Err(AppError::not_found(format!(
            "chat session {session_id} not found"
        )))
    }
}

/// Undoes [`agent_session_delete`]. `NotFound` when the session was never deleted, is
/// already purged or does not exist.
pub fn agent_session_restore(state: &AppState, session_id: &str) -> Result<AgentSession, AppError> {
    if !state
        .db()
        .write(|tx| agent::restore_session(tx, session_id))?
    {
        return Err(AppError::not_found(format!(
            "no deleted chat session {session_id} to restore"
        )));
    }
    load_session(state, session_id)
}

/// Finds `query` in the messages of every live chat (archived ones too), at most 20 hits, one per
/// chat, newest first; see [`spanbay_store::agent::search_agent_messages`]. A chat whose only matches
/// are inside tool results has `in_tool_output` set on its hit.
pub fn agent_session_search(
    state: &AppState,
    query: &str,
    limit: Option<u32>,
) -> Result<Vec<SessionSearchHit>, AppError> {
    Ok(state.db().read(|connection| {
        agent::search_agent_messages(connection, query, limit.unwrap_or(DEFAULT_SEARCH_HITS))
    })?)
}

/// Dismisses the one-time inline note of a chat; returns whether it had one.
pub fn agent_session_dismiss_notice(state: &AppState, session_id: &str) -> Result<bool, AppError> {
    let store = state.db().conn()?;
    live_session(&store, session_id)?;
    Ok(write(&store, |tx| {
        agent::clear_session_notice(tx, session_id)
    })?)
}

/// Binds a chat to a SpanBay workspace and environment: its SpanBay tools act there from now on,
/// whichever workspace the user opens later, after a restart too. An idle chat
/// may move to another workspace or environment; a running chat is never redirected. Binding the
/// same pair again is a no-op.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat or workspace, [`AppError::Conflict`] while the chat
/// is answering.
pub fn agent_session_bind_spanbay(
    state: &AppState,
    session_id: &str,
    workspace_id: &str,
    environment_id: Option<String>,
) -> Result<AgentSession, AppError> {
    let store = state.db().conn()?;
    let session = live_session(&store, session_id)?;
    ensure_workspace_exists(&store, workspace_id)?;
    if let Some(environment) = &environment_id {
        let found = workspace::get_environment(
            &store,
            &WorkspaceId::new(workspace_id)?,
            &EnvironmentId::new(environment)?,
        )?;
        if found.is_none() {
            return Err(AppError::not_found(format!(
                "environment {environment} not found"
            )));
        }
    }
    if session.spanbay_workspace_id.as_deref() == Some(workspace_id)
        && session.spanbay_environment_id == environment_id
    {
        return Ok(session);
    }
    // The idle check and the write are one transaction: a run cannot start in between.
    write(&store, |tx| -> Result<_, AppError> {
        ensure_idle(state, tx, session_id)?;
        if has_active_chat_or_board_work_with(state, tx, session_id) {
            return Err(AppError::conflict("this chat is already answering"));
        }
        Ok(agent::set_session_spanbay_binding(
            tx,
            session_id,
            Some(&SpanBayBinding {
                workspace_id: workspace_id.to_owned(),
                environment_id,
            }),
        )?)
    })?;
    live_session(&store, session_id)
}

/// Whether `chat_session_id` has an active run of its own or an active board.
pub(super) fn has_active_chat_or_board_work(state: &AppState, chat_session_id: &str) -> bool {
    if state.agent.has_active_chat_or_board_work(chat_session_id) {
        return true;
    }
    state
        .db()
        .conn()
        .ok()
        .is_some_and(|conn| has_active_chat_or_board_work_with(state, &conn, chat_session_id))
}

pub(super) fn has_active_chat_or_board_work_with(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    chat_session_id: &str,
) -> bool {
    if state.agent.has_active_chat_or_board_work(chat_session_id) {
        return true;
    }
    agent::load_board(connection, chat_session_id)
        .ok()
        .flatten()
        .is_some_and(|board| {
            matches!(
                board.status,
                spanbay_model::agent::board::BoardStatus::Running
                    | spanbay_model::agent::board::BoardStatus::Attention
            )
        })
}

/// Refuses while the chat answers. A run registers in memory before its row exists, so both
/// views are consulted: the registry first (it covers the whole run), then the store.
fn ensure_idle(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    session_id: &str,
) -> Result<(), AppError> {
    if state.agent.runs.active_for_session(session_id).is_some()
        || agent::has_active_agent_run(connection, session_id)?
    {
        Err(AppError::conflict("this chat is already answering"))
    } else {
        Ok(())
    }
}

/// Refuses a truncation the run after it could not follow: an answering chat or one without a
/// model.
pub(super) fn ensure_ready(
    state: &AppState,
    connection: &spanbay_store::DbConnection,
    session_id: &str,
) -> Result<(), AppError> {
    ensure_idle(state, connection, session_id)?;
    if live_session(connection, session_id)?.target.is_none() {
        return Err(no_model());
    }
    Ok(())
}

/// The file tools' read-before-write record covered reads the truncated turns made; the model no
/// longer sees them, so `edit_file` must read the file again.
fn forget_truncated_reads(state: &AppState, session_id: &str) {
    state.agent.read_hashes.forget_reads(session_id);
}

#[cfg(test)]
/// What deleting `message_id` would remove, for the confirmation text.
pub(crate) fn agent_session_delete_message_preview(
    state: &AppState,
    session_id: &str,
    message_id: &str,
) -> Result<MessageDeletion, AppError> {
    let store = state.db().conn()?;
    live_session(&store, session_id)?;
    agent::preview_message_deletion(&store, session_id, message_id)?
        .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))
}

/// Deletes a message and every later one (see [`spanbay_store::agent::delete_message`]) and
/// returns the session's newest page. Refused while a run is active.
pub fn agent_session_delete_message(
    state: &AppState,
    session_id: &str,
    message_id: &str,
) -> Result<AgentSessionDetail, AppError> {
    let store = state.db().conn()?;
    live_session(&store, session_id)?;
    // The idle check and the write are one transaction: a run cannot start in between.
    write(&store, |tx| -> Result<_, AppError> {
        ensure_idle(state, tx, session_id)?;
        Ok(agent::delete_message(tx, session_id, message_id)?)
    })?
    .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))?;
    let session = live_session(&store, session_id)?;
    newest_page(state, &store, session)
}

/// Edit: deletes `message_id` and every later message and appends `parts` as a new user message
/// (skills and the attached `<context>` parts with their refs carried over, so the chips stay)
/// in one transaction, and returns it; the caller then starts the run that answers it. Refused
/// while a run is active or the chat has no model, so a truncation is never left without the run
/// that follows it.
pub fn agent_message_prepare_edit(
    state: &AppState,
    session_id: &str,
    message_id: &str,
    parts: Vec<HubPart>,
) -> Result<AgentMessage, AppError> {
    validate_user_parts(&parts)?;
    let store = state.db().conn()?;
    live_session(&store, session_id)?;
    let mut message = write(&store, |tx| -> Result<_, AppError> {
        ensure_ready(state, tx, session_id)?;
        let old = agent::get_agent_message(tx, session_id, message_id)?
            .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))?;
        if !old.is_turn_boundary() {
            return Err(AppError::validation(
                "only a message you wrote that opens a turn can be edited",
            ));
        }
        // Contexts go last, as a new message lays them out (`user_authored_texts` relies on it).
        let mut parts = parts;
        parts.extend(context_parts(&old));
        let meta = AgentMessageMeta {
            skills: old.meta.skills,
            skill_snapshots: old.meta.skill_snapshots,
            contexts: old.meta.contexts,
            ..AgentMessageMeta::default()
        };
        Ok(agent::edit_user_message(
            tx, session_id, message_id, parts, meta,
        )?)
    })?
    .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))?;
    forget_truncated_reads(state, session_id);
    fill_attachments(state, &store, std::slice::from_mut(&mut message))?;
    Ok(message)
}

/// The text parts of `message` the user did not write: its attached `<context>` blocks, in order.
fn context_parts(message: &AgentMessage) -> Vec<HubPart> {
    // `user_authored_texts` borrows from `parts`, so identity tells the two apart.
    let authored: Vec<*const u8> = message.user_authored_texts().map(str::as_ptr).collect();
    message
        .parts
        .iter()
        .filter(|part| {
            matches!(part, HubPart::Text { text, .. }
                if !text.is_empty() && !authored.contains(&text.as_ptr()))
        })
        .cloned()
        .collect()
}

/// Retry: deletes every message after the user message that opened the turn of `message_id` and
/// returns that user message; the caller then starts the run that answers it again. Refused like
/// [`agent_message_prepare_edit`].
pub fn agent_message_prepare_retry(
    state: &AppState,
    session_id: &str,
    message_id: &str,
) -> Result<AgentMessage, AppError> {
    let store = state.db().conn()?;
    live_session(&store, session_id)?;
    let mut message = write(&store, |tx| -> Result<_, AppError> {
        ensure_ready(state, tx, session_id)?;
        Ok(agent::prepare_retry(tx, session_id, message_id)?)
    })?
    .ok_or_else(|| AppError::not_found(format!("message {message_id} not found")))?;
    forget_truncated_reads(state, session_id);
    fill_attachments(state, &store, std::slice::from_mut(&mut message))?;
    Ok(message)
}

fn push_citations(out: &mut String, citations: &[HubCitation]) {
    if citations.is_empty() {
        return;
    }
    out.push_str("Sources:\n\n");
    for citation in citations {
        let _ = writeln!(out, "- [{}]({})", citation.title, citation.url);
    }
    out.push('\n');
}

fn push_todos(out: &mut String, todos: &[AgentTodoItem]) {
    if todos.is_empty() {
        return;
    }
    out.push_str("\n## Todos\n\n");
    for todo in todos {
        let (mark, note) = match todo.status {
            AgentTodoStatus::Completed => ("x", ""),
            AgentTodoStatus::Pending => (" ", ""),
            AgentTodoStatus::InProgress => (" ", " (in progress)"),
            AgentTodoStatus::Cancelled => (" ", " (cancelled)"),
        };
        let _ = writeln!(out, "- [{mark}] {}{note}", todo.content);
    }
}

fn markdown(session: &AgentSession, messages: &[AgentMessage]) -> String {
    let mut out = format!("# {}\n\n", session.title);
    if let Some(target) = &session.target {
        let _ = writeln!(out, "- Model: {}", target.label());
    }
    if let Some(dir) = &session.workspace_dir {
        let _ = writeln!(out, "- Folder: {dir}");
    }
    for message in messages {
        let heading = match message.role {
            AgentRole::Summary => "Summary of earlier messages",
            AgentRole::User => "User",
            AgentRole::Assistant => "Assistant",
            AgentRole::Tool => "Tool results",
        };
        let _ = write!(out, "\n## {heading}\n\n");
        for attachment in &message.attachments {
            let _ = writeln!(
                out,
                "**Attachment** {} ({}, {} bytes)\n",
                attachment.name, attachment.media_type, attachment.size_bytes
            );
        }
        for part in &message.parts {
            match part {
                HubPart::Text {
                    text, citations, ..
                } => {
                    let _ = write!(out, "{}\n\n", text.trim());
                    push_citations(&mut out, citations);
                }
                HubPart::Refusal { text } => {
                    let _ = write!(out, "{}\n\n", text.trim());
                }
                HubPart::Reasoning { text, .. } if !text.trim().is_empty() => {
                    let _ = write!(
                        out,
                        "<details><summary>Reasoning</summary>\n\n{}\n\n</details>\n\n",
                        text.trim()
                    );
                }
                HubPart::ToolCall {
                    name, arguments, ..
                } => {
                    let _ = write!(
                        out,
                        "**Tool call** `{name}`\n\n```json\n{arguments}\n```\n\n"
                    );
                }
                HubPart::ToolResult {
                    name,
                    content,
                    is_error,
                    ..
                } => {
                    let text: String = content
                        .iter()
                        .filter_map(|part| match part {
                            HubPart::Text { text, .. } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = write!(
                        out,
                        "**{}** `{}`\n\n```\n{}\n```\n\n",
                        if *is_error {
                            "Tool error"
                        } else {
                            "Tool result"
                        },
                        name.as_deref().unwrap_or("tool"),
                        text
                    );
                }
                HubPart::Image { .. } => out.push_str("[image]\n\n"),
                HubPart::Document { document } => {
                    let name = document.name.as_deref().unwrap_or(&document.media_type);
                    let _ = write!(out, "[document: {name}]\n\n");
                }
                HubPart::Audio { .. } => out.push_str("[audio]\n\n"),
                HubPart::ServerToolResult { citations, .. } => push_citations(&mut out, citations),
                HubPart::Reasoning { .. } | HubPart::ServerToolUse { .. } => {}
            }
        }
        if message.partial {
            out.push_str("> Interrupted: this answer is incomplete.\n");
        }
        if let Some(error) = &message.error {
            let _ = writeln!(out, "> Stopped: {error}");
        }
    }
    push_todos(&mut out, &session.todos);
    out
}

/// The JSON export: the session, every message in order and the runs.
#[derive(Serialize)]
struct SessionExport<'a> {
    session: &'a AgentSession,
    messages: &'a [AgentMessage],
    runs: &'a [AgentRunSummary],
}

/// The export with known secret values, credential fields and token shapes replaced,
/// and how many it replaced. The secret store is read after the connection is returned.
fn redacted_export(
    state: &AppState,
    session_id: &str,
    format: AgentExportFormat,
) -> Result<(String, u32), AppError> {
    let raw = raw_export(state, session_id, format)?;
    let needles = match state.secrets().try_active_redaction_needles() {
        Ok(raw_needles) => spanbay_agent_policy::secret_guard::expand_needles(raw_needles),
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.export",
                &format!(
                    "secret store unreadable, refusing redacted session export: {}",
                    error.message()
                ),
            );
            return Err(AppError::internal(
                crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE,
            ));
        }
    };
    Ok(spanbay_llm::llm::capture::redact_text(&raw, &needles))
}

/// The session as a Markdown transcript (messages, attachments, documents, citations and task
/// list), or as JSON holding the session, its messages and its runs. Redacted unless `redact` is `Some(false)`.
pub fn agent_session_export_redacted(
    state: &AppState,
    session_id: &str,
    format: AgentExportFormat,
    redact: Option<bool>,
) -> Result<String, AppError> {
    if redact == Some(false) {
        return raw_export(state, session_id, format);
    }
    redacted_export(state, session_id, format).map(|(text, _)| text)
}

fn raw_export(
    state: &AppState,
    session_id: &str,
    format: AgentExportFormat,
) -> Result<String, AppError> {
    let store = state.db().conn()?;
    let session = live_session(&store, session_id)?;
    match format {
        AgentExportFormat::Markdown => {
            let mut messages = agent::list_agent_messages(&store, session_id)?;
            fill_attachments(state, &store, &mut messages)?;
            drop(store);
            Ok(markdown(&session, &messages))
        }
        AgentExportFormat::Json => {
            let mut messages = agent::list_agent_messages(&store, session_id)?;
            fill_attachments(state, &store, &mut messages)?;
            let runs = agent::list_agent_runs(&store, Some(session_id), false, MAX_RUNS)?;
            drop(store);
            serde_json::to_string_pretty(&SessionExport {
                session: &session,
                messages: &messages,
                runs: &runs,
            })
            .map_err(|error| AppError::internal(error.to_string()))
        }
    }
}
