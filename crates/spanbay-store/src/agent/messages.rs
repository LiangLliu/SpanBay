//! Message rows: append, partial streaming rows, the crash-safe tool turn, the message list (read
//! and paged), model history and compaction summaries. A session's messages are one list ordered
//! by `seq`; edit, retry and delete live in `edits.rs`; what a row puts into the search index
//! lives in `messages/indexing.rs`.

mod indexing;
mod query;
#[cfg(test)]
mod tests;

pub use query::{
    get_agent_message, list_agent_messages, list_messages_after, list_messages_around,
    list_messages_page, list_model_history, list_run_messages_with_prompt, list_runs_messages,
    list_sessions_user_messages,
};

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::id::uuid_v4;
use spanbay_base::time::now_ms;
use spanbay_model::agent::{AgentMessage, AgentMessageMeta, AgentRole, AgentStopReason};
use spanbay_model::hub::HubPart;

use super::{invalid_data, require_session};
use crate::agent::attachments::link_attachments_on;
use crate::{StorageError, Tx};
pub use indexing::PENDING_RESULT_TEXT;
use indexing::{attachment_ids, indexed_text, search_text};

pub(super) use query::load_message;

/// The predicate of a turn boundary on an `agent_messages` row aliased `m`: a user message that
/// is a new instruction, not a summary, a steer or a message the app wrote.
pub(super) const BOUNDARY_SQL: &str = "(m.role = 'user'
    AND COALESCE(json_extract(m.meta_json, '$.steered'), 0) = 0
    AND COALESCE(json_extract(m.meta_json, '$.system'), 0) = 0)";

/// A new finished message with no usage, model, error, cost or attachments. `seq` is a
/// placeholder: the insert assigns the stored value.
pub(super) fn new_message(
    session_id: &str,
    id: String,
    role: AgentRole,
    parts: Vec<HubPart>,
    run_id: Option<String>,
    meta: AgentMessageMeta,
    created_at_ms: i64,
) -> AgentMessage {
    AgentMessage {
        id,
        session_id: session_id.to_owned(),
        seq: 0,
        role,
        parts,
        usage: None,
        model: None,
        error: None,
        run_id,
        partial: false,
        cost_micro_usd: 0,
        cost_currency: None,
        meta,
        attachments: Vec::new(),
        created_at_ms,
    }
}

/// The `seq` a new message of the session takes: one past the largest.
pub(super) fn next_seq(connection: &Connection, session_id: &str) -> Result<i64, StorageError> {
    Ok(connection
        .prepare_cached(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM agent_messages WHERE session_id = ?1",
        )?
        .query_row(params![session_id], |row| row.get(0))?)
}

/// Bumps a session's change time to `at_ms` (never backwards).
pub(super) fn touch_session(tx: &Tx<'_>, session_id: &str, at_ms: i64) -> Result<(), StorageError> {
    tx.prepare_cached(
        "UPDATE agent_sessions SET updated_at_ms = MAX(updated_at_ms, ?2) WHERE id = ?1",
    )?
    .execute(params![session_id, at_ms])?;
    Ok(())
}

/// `(partial, session_id, seq, created_at_ms)` of the stored message `id`, `None` when there is none.
fn row_state(
    connection: &Connection,
    id: &str,
) -> Result<Option<(bool, String, i64, i64)>, StorageError> {
    Ok(connection
        .prepare_cached(
            "SELECT partial, session_id, seq, created_at_ms FROM agent_messages WHERE id = ?1",
        )?
        .query_row(params![id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .optional()?)
}

/// Links the attachments `parts` reference to `message_id`. A reference to an attachment that
/// does not exist fails on its foreign key, so the surrounding transaction rolls back and a
/// message can never point at a missing blob.
pub(super) fn link_part_attachments(
    tx: &Tx<'_>,
    message_id: &str,
    parts: &[HubPart],
) -> Result<(), StorageError> {
    link_attachments_on(tx, message_id, &attachment_ids(parts))
}

/// Inserts `message` as the last message of its session (`seq` one past the largest).
pub(super) fn insert_last(tx: &Tx<'_>, message: &AgentMessage) -> Result<i64, StorageError> {
    let seq = next_seq(tx, &message.session_id)?;
    tx.prepare_cached(
        "
        INSERT INTO agent_messages (
            id, session_id, seq, role, parts_json, usage_json, model, error, search_text,
            created_at_ms, run_id, cost_micro_usd, cost_currency, partial, meta_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ",
    )?
    .execute(params![
        message.id,
        message.session_id,
        seq,
        message.role.as_str(),
        serde_json::to_string(&message.parts)?,
        message
            .usage
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
        message.model,
        message.error,
        indexed_text(message),
        message.created_at_ms,
        message.run_id,
        message.cost_micro_usd,
        message.cost_currency,
        message.partial,
        serde_json::to_string(&message.meta)?,
    ])?;
    link_part_attachments(tx, &message.id, &message.parts)?;
    Ok(seq)
}

/// Finishes the unfinished row of `message.id` in place: it keeps its `seq` and takes everything
/// else from `message`.
fn finish_partial_in_place(tx: &Tx<'_>, message: &AgentMessage) -> Result<(), StorageError> {
    tx.prepare_cached(
        "
        UPDATE agent_messages
        SET role = ?2, parts_json = ?3, usage_json = ?4, model = ?5, error = ?6,
            search_text = ?7, run_id = ?8, cost_micro_usd = ?9,
            partial = ?10, meta_json = ?11, cost_currency = ?12
        WHERE id = ?1
        ",
    )?
    .execute(params![
        message.id,
        message.role.as_str(),
        serde_json::to_string(&message.parts)?,
        message
            .usage
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
        message.model,
        message.error,
        indexed_text(message),
        message.run_id,
        message.cost_micro_usd,
        message.partial,
        serde_json::to_string(&message.meta)?,
        message.cost_currency,
    ])?;
    link_part_attachments(tx, &message.id, &message.parts)
}

/// Stores `message` as the last message of its session; returns the stored row. When
/// `message.id` is an unfinished (`partial`) row of the session, that row is finished in place
/// instead: it keeps its `seq`, takes the new content and loses the `partial` flag unless
/// `message.partial` still says so.
fn store_last(tx: &Tx<'_>, message: &AgentMessage) -> Result<AgentMessage, StorageError> {
    let session_id = &message.session_id;
    let (seq, created_at_ms) = match row_state(tx, &message.id)? {
        Some((true, owner, seq, created_at_ms)) if owner == *session_id => {
            finish_partial_in_place(tx, message)?;
            (seq, created_at_ms)
        }
        Some(_) => {
            return Err(invalid_data(format!(
                "message {} is already stored",
                message.id
            )));
        }
        None => {
            require_session(tx, session_id)?;
            let seq = insert_last(tx, message)?;
            (seq, message.created_at_ms)
        }
    };
    touch_session(tx, session_id, message.created_at_ms)?;
    Ok(AgentMessage {
        seq,
        created_at_ms,
        attachments: Vec::new(),
        ..message.clone()
    })
}

/// Inserts or updates an unfinished (`partial`) assistant message row inside an active
/// transaction without reading the stored row back.
fn upsert_partial_assistant_on(
    tx: &Tx<'_>,
    session_id: &str,
    run_id: &str,
    message_id: &str,
    parts: Vec<HubPart>,
) -> Result<(), StorageError> {
    match row_state(tx, message_id)? {
        Some((true, owner, _, _)) if owner == session_id => {
            tx.prepare_cached("UPDATE agent_messages SET parts_json = ?2 WHERE id = ?1")?
                .execute(params![message_id, serde_json::to_string(&parts)?])?;
            link_part_attachments(tx, message_id, &parts)?;
            Ok(())
        }
        Some(_) => Err(invalid_data(format!(
            "message {message_id} is not an unfinished message of this chat"
        ))),
        None => {
            let message = AgentMessage {
                partial: true,
                ..new_message(
                    session_id,
                    message_id.to_owned(),
                    AgentRole::Assistant,
                    parts,
                    Some(run_id.to_owned()),
                    AgentMessageMeta::default(),
                    now_ms(),
                )
            };
            require_session(tx, session_id)?;
            let _ = insert_last(tx, &message)?;
            touch_session(tx, session_id, message.created_at_ms)?;
            Ok(())
        }
    }
}

/// Appends `message` to the session: its `seq` is assigned here (any value in `message` is
/// ignored) and the session's change time moves to the message time. A message whose id is an
/// unfinished row (see [`upsert_partial_assistant_fast`]) finishes that row in
/// place. Attachments the parts reference are linked in the same transaction.
pub fn append_agent_message(
    tx: &Tx<'_>,
    message: &AgentMessage,
) -> Result<AgentMessage, StorageError> {
    store_last(tx, message)
}

/// Whether `session_id` already holds any user message (a resumed chat has one; a fresh
/// session does not).
///
/// # Errors
/// [`StorageError::Sqlite`] on a failed query.
pub fn agent_session_has_user_messages(
    connection: &Connection,
    session_id: &str,
) -> Result<bool, StorageError> {
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM agent_messages
                           WHERE session_id = ?1 AND role = 'user')",
        )?
        .query_row(params![session_id], |row| row.get::<_, bool>(0))?)
}

/// Records why the run ended on the last assistant message it stored (`meta.stop_reason`).
pub fn set_message_stop_reason(
    tx: &Tx<'_>,
    message_id: &str,
    stop_reason: AgentStopReason,
) -> Result<(), StorageError> {
    tx.prepare_cached(
        "UPDATE agent_messages SET meta_json = json_set(meta_json, '$.stop_reason', ?2)
             WHERE id = ?1",
    )?
    .execute(params![message_id, stop_reason.as_str()])?;
    Ok(())
}

/// Saves the in-flight assistant message `message_id` of `run_id` with the content so far:
/// the first call appends a `partial` row, later calls replace its parts in place (nothing else changes, and the search index is not
/// touched). Finish it with [`append_agent_message`] or
/// [`append_assistant_with_pending_results`] using the same id. After a
/// crash the row stays, marked `partial`. Fails when `message_id` is a finished message.
#[cfg(test)]
pub(crate) fn upsert_partial_assistant(
    tx: &Tx<'_>,
    session_id: &str,
    run_id: &str,
    message_id: &str,
    parts: Vec<HubPart>,
) -> Result<AgentMessage, StorageError> {
    upsert_partial_assistant_on(tx, session_id, run_id, message_id, parts)?;
    load_message(tx, session_id, message_id)?
        .ok_or_else(|| invalid_data(format!("message {message_id} vanished")))
}

/// Like `upsert_partial_assistant` (test helper), but avoids re-reading the stored row when the caller
/// discards the returned [`AgentMessage`].
pub fn upsert_partial_assistant_fast(
    tx: &Tx<'_>,
    session_id: &str,
    run_id: &str,
    message_id: &str,
    parts: Vec<HubPart>,
) -> Result<(), StorageError> {
    upsert_partial_assistant_on(tx, session_id, run_id, message_id, parts)
}

/// Stores an assistant message that calls tools together with the tool message that will
/// carry their results, in one transaction, so a crash can never leave a call without an
/// answer. The assistant message is appended (or finishes the unfinished row of its id) and the
/// tool message follows it. `tool`'s own
/// parts are ignored: it is stored with one placeholder `ToolResult` per `ToolCall` of
/// `assistant`, in call order, each an error reading `[interrupted before tool finished]`.
/// Replace them one by one with [`update_tool_result_part`]. Both rows are
/// stored finished (`partial = 0`). Returns both stored messages.
pub fn append_assistant_with_pending_results(
    tx: &Tx<'_>,
    assistant: &AgentMessage,
    tool: &AgentMessage,
) -> Result<(AgentMessage, AgentMessage), StorageError> {
    if assistant.role != AgentRole::Assistant
        || tool.role != AgentRole::Tool
        || assistant.session_id != tool.session_id
    {
        return Err(invalid_data(
            "a tool turn is an assistant message and a tool message of one session",
        ));
    }
    let placeholders: Vec<HubPart> = assistant
        .parts
        .iter()
        .filter_map(|part| match part {
            HubPart::ToolCall { id, name, .. } => Some(HubPart::ToolResult {
                call_id: id.clone(),
                name: Some(name.clone()),
                content: vec![HubPart::text(PENDING_RESULT_TEXT)],
                is_error: true,
            }),
            _ => None,
        })
        .collect();
    if placeholders.is_empty() {
        return Err(invalid_data("the assistant message calls no tool"));
    }
    let assistant = AgentMessage {
        partial: false,
        ..assistant.clone()
    };
    let tool = AgentMessage {
        parts: placeholders,
        partial: false,
        ..tool.clone()
    };
    let assistant = store_last(tx, &assistant)?;
    let tool = store_last(tx, &tool)?;
    Ok((assistant, tool))
}

/// Replaces the `ToolResult` part answering `call_id` in message `message_id` with `result`
/// (itself a `ToolResult` for `call_id`), in a transaction. Idempotent. Returns `false`
/// when the message does not exist or holds no result for `call_id`.
pub fn update_tool_result_part(
    tx: &Tx<'_>,
    message_id: &str,
    call_id: &str,
    result: &HubPart,
) -> Result<bool, StorageError> {
    Ok(update_tool_result_parts(tx, message_id, &[(call_id, result)])? > 0)
}

/// Replaces multiple `ToolResult` parts in `message_id` inside one transaction with a single
/// `parts_json` read/deserialize/serialize/write (avoids O(K^2) JSON round-trips after a
/// parallel tool batch). Returns how many parts were replaced.
pub fn update_tool_result_parts(
    tx: &Tx<'_>,
    message_id: &str,
    updates: &[(&str, &HubPart)],
) -> Result<usize, StorageError> {
    if updates.is_empty() {
        return Ok(0);
    }
    for &(call_id, result) in updates {
        if !matches!(result, HubPart::ToolResult { call_id: id, .. } if id == call_id) {
            return Err(invalid_data(format!(
                "the replacement must be a tool result for call {call_id}"
            )));
        }
    }
    let Some(parts_json) = tx
        .prepare_cached("SELECT parts_json FROM agent_messages WHERE id = ?1")?
        .query_row(params![message_id], |row| row.get::<_, String>(0))
        .optional()?
    else {
        return Ok(0);
    };
    let mut parts: Vec<HubPart> = serde_json::from_str(&parts_json)?;
    let mut updated = 0_usize;
    for &(call_id, result) in updates {
        if let Some(slot) = parts
            .iter_mut()
            .find(|part| matches!(part, HubPart::ToolResult { call_id: id, .. } if id == call_id))
        {
            *slot = result.clone();
            updated += 1;
        }
    }
    if updated == 0 {
        return Ok(0);
    }
    tx.prepare_cached("UPDATE agent_messages SET parts_json = ?2, search_text = ?3 WHERE id = ?1")?
        .execute(params![
            message_id,
            serde_json::to_string(&parts)?,
            search_text(&parts)
        ])?;
    Ok(updated)
}

/// Appends the summary that replaces history up to and including `compacted_through` (a
/// message of the session), with `meta` (the skills it attaches again), to the session and
/// returns it. The summary row
/// records the cut as its `compacted_through_seq`; the replaced rows stay stored for display
/// and [`list_model_history`] skips them.
pub fn append_compaction_summary(
    tx: &Tx<'_>,
    session_id: &str,
    run_id: Option<&str>,
    parts: Vec<HubPart>,
    compacted_through: &str,
    meta: AgentMessageMeta,
) -> Result<AgentMessage, StorageError> {
    let Some(through_seq) = tx
        .query_row(
            "SELECT seq FROM agent_messages WHERE id = ?1 AND session_id = ?2",
            params![compacted_through, session_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
    else {
        return Err(invalid_data(format!(
            "message {compacted_through} is not a message of chat {session_id}"
        )));
    };
    let summary = store_last(
        tx,
        &new_message(
            session_id,
            format!("am_{}", uuid_v4()),
            AgentRole::Summary,
            parts,
            run_id.map(str::to_owned),
            meta,
            now_ms(),
        ),
    )?;
    tx.execute(
        "UPDATE agent_messages SET compacted_through_seq = ?2 WHERE id = ?1",
        params![summary.id, through_seq],
    )?;
    Ok(summary)
}
