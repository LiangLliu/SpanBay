//! Queue use-cases: the messages a chat holds back while a run is active. Whether the queue
//! runs on or waits for a resume is the run registry's state, not stored here.

use spanbay_agent::agent::dto::ContextRef;
use spanbay_agent::agent::registry::SteerMessage;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::board::BoardMode;
use spanbay_model::agent::{QueuedContent, QueuedTurn};
use spanbay_store::agent;

use super::context_payload::MAX_CONTEXTS_PER_MESSAGE;
use super::host::blocking;
use super::run::{dispatch_next, queue_changed, queued_context_parts, requeue_front};
use super::sessions::{load_session, validate_user_parts_with_contexts};

/// A queued message's content from the command's arguments.
fn content(
    parts: Vec<HubPart>,
    skills: Vec<String>,
    contexts: &[ContextRef],
    board_mode: BoardMode,
) -> QueuedContent {
    QueuedContent {
        parts,
        skills,
        contexts: contexts
            .iter()
            .filter_map(|context| serde_json::to_value(context).ok())
            .collect(),
        board_mode,
    }
}

fn queue_of(state: &AppState, session_id: &str) -> Result<Vec<QueuedTurn>, AppError> {
    Ok(agent::list_queue(&*state.db().conn()?, session_id)?)
}

/// Queues `content` (its parts validated like any user message) behind the chat's active run and
/// returns the queue. A full queue (5 messages) is a `Conflict` reading `Queue is full (5)`.
fn add_queue(
    state: &AppState,
    session_id: &str,
    content: &QueuedContent,
) -> Result<Vec<QueuedTurn>, AppError> {
    if content.contexts.len() > MAX_CONTEXTS_PER_MESSAGE {
        return Err(AppError::validation(format!(
            "A message can attach at most {MAX_CONTEXTS_PER_MESSAGE} context items (got {}).",
            content.contexts.len()
        )));
    }
    validate_user_parts_with_contexts(&content.parts, !content.contexts.is_empty())?;
    load_session(state, session_id)?;
    state.db().write(|tx| -> Result<Vec<QueuedTurn>, AppError> {
        agent::add_queued_turn(tx, session_id, content)?
            .ok_or_else(|| AppError::conflict("Queue is full (5)"))?;
        Ok(agent::list_queue(tx, session_id)?)
    })
}

/// Replaces the content of queued message `queue_id` and returns the queue.
fn update_queue(
    state: &AppState,
    session_id: &str,
    queue_id: &str,
    content: &QueuedContent,
) -> Result<Vec<QueuedTurn>, AppError> {
    if content.contexts.len() > MAX_CONTEXTS_PER_MESSAGE {
        return Err(AppError::validation(format!(
            "A message can attach at most {MAX_CONTEXTS_PER_MESSAGE} context items (got {}).",
            content.contexts.len()
        )));
    }
    validate_user_parts_with_contexts(&content.parts, !content.contexts.is_empty())?;
    load_session(state, session_id)?;
    state.db().write(|tx| -> Result<Vec<QueuedTurn>, AppError> {
        // An edit keeps the board switch the message was queued with.
        let mut content = content.clone();
        if let Some(turn) = agent::list_queue(tx, session_id)?
            .into_iter()
            .find(|turn| turn.id == queue_id)
        {
            content.board_mode = turn.board_mode;
        }
        if !agent::update_queued_turn(tx, session_id, queue_id, &content)? {
            return Err(AppError::not_found(format!(
                "queued message {queue_id} not found"
            )));
        }
        Ok(agent::list_queue(tx, session_id)?)
    })
}

/// Removes queued message `queue_id` and returns the queue.
fn remove_queue(
    state: &AppState,
    session_id: &str,
    queue_id: &str,
) -> Result<Vec<QueuedTurn>, AppError> {
    load_session(state, session_id)?;
    state.db().write(|tx| -> Result<Vec<QueuedTurn>, AppError> {
        if !agent::remove_queued_turn(tx, session_id, queue_id)? {
            return Err(AppError::not_found(format!(
                "queued message {queue_id} not found"
            )));
        }
        Ok(agent::list_queue(tx, session_id)?)
    })
}

/// Empties the chat's queue and returns it (empty).
fn clear_queue(state: &AppState, session_id: &str) -> Result<Vec<QueuedTurn>, AppError> {
    load_session(state, session_id)?;
    state.db().write(|tx| -> Result<Vec<QueuedTurn>, AppError> {
        agent::clear_queue(tx, session_id)?;
        Ok(agent::list_queue(tx, session_id)?)
    })
}

/// The chat's queued messages, first to run first.
pub fn agent_queue_list_impl(
    state: &AppState,
    session_id: &str,
) -> Result<Vec<QueuedTurn>, AppError> {
    load_session(state, session_id)?;
    queue_of(state, session_id)
}

/// Same as the queue use-case it wraps, and tells the chat's run stream the queue changed. In an
/// idle chat whose queue is not paused the message starts at once (a queue that is
/// neither paused nor empty always has a run going).
///
/// # Errors
/// As the wrapped operation.
pub async fn agent_queue_add_impl(
    state: &AppState,
    session_id: &str,
    parts: Vec<HubPart>,
    skills: Vec<String>,
    contexts: &[ContextRef],
    board_mode: BoardMode,
) -> Result<Vec<QueuedTurn>, AppError> {
    let queued = content(parts, skills, contexts, board_mode);
    let id = session_id.to_owned();
    let queue = blocking(state, move |state| {
        let queue = add_queue(state, &id, &queued)?;
        queue_changed(state, &id);
        Ok::<_, AppError>(queue)
    })
    .await??;
    if state.agent.runs.active_for_session(session_id).is_some()
        || state.agent.runs.queue_paused(session_id)
    {
        return Ok(queue);
    }
    dispatch_next(state, session_id).await;
    let id = session_id.to_owned();
    blocking(state, move |state| queue_of(state, &id)).await?
}

/// Same as the queue use-case it wraps, and tells the chat's run stream the queue changed.
///
/// # Errors
/// As the wrapped operation.
pub fn agent_queue_update_impl(
    state: &AppState,
    session_id: &str,
    queue_id: &str,
    parts: Vec<HubPart>,
    skills: Vec<String>,
    contexts: &[ContextRef],
) -> Result<Vec<QueuedTurn>, AppError> {
    let queue = update_queue(
        state,
        session_id,
        queue_id,
        &content(parts, skills, contexts, BoardMode::Auto),
    )?;
    queue_changed(state, session_id);
    Ok(queue)
}

/// Same as the queue use-case it wraps, and tells the chat's run stream the queue changed.
///
/// # Errors
/// As the wrapped operation.
pub fn agent_queue_remove_impl(
    state: &AppState,
    session_id: &str,
    queue_id: &str,
) -> Result<Vec<QueuedTurn>, AppError> {
    let queue = remove_queue(state, session_id, queue_id)?;
    queue_changed(state, session_id);
    Ok(queue)
}

/// Same as the queue use-case it wraps, and tells the chat's run stream the queue changed.
///
/// # Errors
/// As the wrapped operation.
pub fn agent_queue_clear_impl(
    state: &AppState,
    session_id: &str,
) -> Result<Vec<QueuedTurn>, AppError> {
    let queue = clear_queue(state, session_id)?;
    queue_changed(state, session_id);
    Ok(queue)
}

/// Moves queued message `queue_id` into the chat's active run as a steer message: it joins at the
/// next step boundary. A steer the run ends before taking goes back to the front of the queue
/// (paused). `false` when the chat has no active run or the message is gone.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat; the errors of reading the objects it mentions.
pub async fn agent_queue_steer_impl(
    state: &AppState,
    session_id: &str,
    queue_id: &str,
) -> Result<bool, AppError> {
    let Some(run) = state
        .agent
        .runs
        .active_for_session(session_id)
        .filter(|run| run.status().is_active())
    else {
        return Ok(false);
    };
    let (id, queued) = (session_id.to_owned(), queue_id.to_owned());
    let taken = blocking(state, move |state| {
        load_session(state, &id)?;
        let Some(turn) = queue_of(state, &id)?
            .into_iter()
            .find(|turn| turn.id == queued)
        else {
            return Ok(None);
        };
        let content = QueuedContent {
            parts: turn.parts,
            skills: turn.skills,
            contexts: turn.contexts,
            board_mode: turn.board_mode,
        };
        // Mentions are read before the message leaves the queue, so a failure keeps it there.
        let (context_parts, context_meta) = queued_context_parts(state, &id, &content)?;
        let removed = state
            .db()
            .write(|tx| agent::take_queued_turn(tx, &id, &queued))?;
        Ok::<_, AppError>(removed.map(|_| SteerMessage {
            parts: content.parts,
            context_parts,
            context_meta,
            contexts: content.contexts,
            skills: content.skills,
            board_mode: content.board_mode,
        }))
    })
    .await??;
    let Some(message) = taken else {
        return Ok(false);
    };
    match run.try_push_steer(message) {
        Ok(()) => {
            queue_changed(state, session_id);
            Ok(true)
        }
        Err(steer) => {
            // The run ended before the steer could be accepted: restore the ORIGINAL user parts
            // and `ContextRef`s at the front of the queue (never the expanded `<context>` XML).
            let content = QueuedContent {
                parts: steer.parts,
                skills: steer.skills,
                contexts: steer.contexts,
                board_mode: steer.board_mode,
            };
            requeue_front(state, session_id, content).await;
            queue_changed(state, session_id);
            Ok(false)
        }
    }
}
