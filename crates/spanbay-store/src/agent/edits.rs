//! Edits of a session's message list: edit and retry truncate it, delete removes a suffix.
//!
//! A session's messages are one list ordered by `seq` (D-393). Editing a past user message or
//! retrying a turn deletes every later message in the same transaction. The runs, the tool-call
//! audit and the file-change journal of the removed turns stay: their spend and their effects on
//! disk happened, and a pending change keeps its Keep and Undo. Deleting a message lives in
//! `edits/delete.rs`.

mod delete;
#[cfg(test)]
mod tests;

pub use delete::{delete_message, preview_message_deletion};

use rusqlite::{OptionalExtension, params};

use spanbay_base::id::uuid_v4;
use spanbay_base::time::now_ms;
use spanbay_model::agent::{AgentMessage, AgentMessageMeta, AgentRole};
use spanbay_model::hub::HubPart;

use super::invalid_data;
use super::messages::{BOUNDARY_SQL, insert_last, load_message, new_message, touch_session};
use crate::{StorageError, Tx};

/// Deletes the messages of `session_id` from `from_seq` on; their attachment links and search
/// entries go with them.
fn truncate_from(tx: &Tx<'_>, session_id: &str, from_seq: i64) -> Result<(), StorageError> {
    tx.prepare_cached("DELETE FROM agent_messages WHERE session_id = ?1 AND seq >= ?2")?
        .execute(params![session_id, from_seq])?;
    Ok(())
}

/// Edit: deletes `message_id` and every later message, then appends a new user message with
/// `parts` and `meta`, so the next run answers it. Only a user message that opens a turn can be
/// edited. Linked attachments follow `parts`: carry the old `AttachmentRef`s over to keep them.
/// Returns the new message, or `None` when `message_id` is not a message of the session.
pub fn edit_user_message(
    tx: &Tx<'_>,
    session_id: &str,
    message_id: &str,
    parts: Vec<HubPart>,
    meta: AgentMessageMeta,
) -> Result<Option<AgentMessage>, StorageError> {
    let Some(old) = load_message(tx, session_id, message_id)? else {
        return Ok(None);
    };
    if !old.is_turn_boundary() {
        return Err(invalid_data(
            "only a user message that opens a turn can be edited",
        ));
    }
    truncate_from(tx, session_id, old.seq)?;
    let now = now_ms();
    let message = new_message(
        session_id,
        format!("am_{}", uuid_v4()),
        AgentRole::User,
        parts,
        None,
        meta,
        now,
    );
    insert_last(tx, &message)?;
    touch_session(tx, session_id, now)?;
    load_message(tx, session_id, &message.id)?
        .ok_or_else(|| invalid_data("the edited message vanished"))
        .map(Some)
}

/// Retry: finds the user message that opened the turn `message_id` belongs to (the message itself
/// when it opens one; steer messages never do) and deletes every message after it, so the next
/// run answers it again. Returns that user message, or `None` when `message_id` is not a message
/// of the session.
pub fn prepare_retry(
    tx: &Tx<'_>,
    session_id: &str,
    message_id: &str,
) -> Result<Option<AgentMessage>, StorageError> {
    let Some(target) = load_message(tx, session_id, message_id)? else {
        return Ok(None);
    };
    let opener: Option<String> = tx
        .prepare_cached(&format!(
            "SELECT m.id FROM agent_messages m
             WHERE m.session_id = ?1 AND m.seq <= ?2 AND {BOUNDARY_SQL}
             ORDER BY m.seq DESC LIMIT 1"
        ))?
        .query_row(params![session_id, target.seq], |row| row.get(0))
        .optional()?;
    let opener = match opener {
        Some(id) => load_message(tx, session_id, &id)?,
        None => None,
    }
    .ok_or_else(|| invalid_data("no user message opens this turn"))?;
    truncate_from(tx, session_id, opener.seq + 1)?;
    touch_session(tx, session_id, now_ms())?;
    Ok(Some(opener))
}
