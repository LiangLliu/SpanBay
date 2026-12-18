//! The per-session queue of messages waiting for the active run to end (`agent_queue`).

#[cfg(test)]
mod tests;

use rusqlite::{Connection, params};

use spanbay_base::id::uuid_v4;
use spanbay_base::time::now_ms;
use spanbay_model::agent::board::BoardMode;
use spanbay_model::agent::{MAX_QUEUED_TURNS, QueuedContent, QueuedTurn};

use super::require_session;
use crate::sql::to_u32;
use crate::{StorageError, Tx};

fn turn_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(QueuedTurn, String)> {
    Ok((
        QueuedTurn {
            id: row.get(0)?,
            session_id: row.get(1)?,
            ord: to_u32(row.get(2)?),
            parts: Vec::new(),
            skills: Vec::new(),
            contexts: Vec::new(),
            created_at_ms: row.get(4)?,
            board_mode: BoardMode::Auto,
        },
        row.get(3)?,
    ))
}

fn list(connection: &Connection, session_id: &str) -> Result<Vec<QueuedTurn>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT id, session_id, ord, content_json, created_ms FROM agent_queue
         WHERE session_id = ?1 ORDER BY ord, id",
    )?;
    let rows = statement.query_map(params![session_id], turn_from_row)?;
    let mut turns = Vec::new();
    for row in rows {
        let (mut turn, content) = row?;
        let content: QueuedContent = serde_json::from_str(&content)?;
        (turn.parts, turn.skills, turn.contexts, turn.board_mode) = (
            content.parts,
            content.skills,
            content.contexts,
            content.board_mode,
        );
        turns.push(turn);
    }
    Ok(turns)
}

/// Rewrites `ord` as 0, 1, 2, … in the current order, so removal leaves no gap.
fn renumber(tx: &Tx<'_>, session_id: &str) -> Result<(), StorageError> {
    tx.prepare_cached(
        "UPDATE agent_queue SET ord = (
             SELECT COUNT(*) FROM agent_queue other
             WHERE other.session_id = agent_queue.session_id
               AND (other.ord < agent_queue.ord
                    OR (other.ord = agent_queue.ord AND other.id < agent_queue.id)))
         WHERE session_id = ?1",
    )?
    .execute(params![session_id])?;
    Ok(())
}

/// Queues `content` at the end of the session's queue. Returns `None` when the queue already
/// holds [`MAX_QUEUED_TURNS`] messages; an unknown session is invalid.
pub fn add_queued_turn(
    tx: &Tx<'_>,
    session_id: &str,
    content: &QueuedContent,
) -> Result<Option<QueuedTurn>, StorageError> {
    require_session(tx, session_id)?;
    let queued: i64 = tx
        .prepare_cached("SELECT COUNT(*) FROM agent_queue WHERE session_id = ?1")?
        .query_row(params![session_id], |row| row.get(0))?;
    if usize::try_from(queued).unwrap_or(usize::MAX) >= MAX_QUEUED_TURNS {
        return Ok(None);
    }
    let turn = QueuedTurn {
        id: format!("aq_{}", uuid_v4()),
        session_id: session_id.to_owned(),
        ord: to_u32(queued),
        parts: content.parts.clone(),
        skills: content.skills.clone(),
        contexts: content.contexts.clone(),
        created_at_ms: now_ms(),
        board_mode: content.board_mode,
    };
    tx.prepare_cached(
        "INSERT INTO agent_queue (id, session_id, ord, content_json, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        turn.id,
        turn.session_id,
        turn.ord,
        serde_json::to_string(content)?,
        turn.created_at_ms,
    ])?;
    Ok(Some(turn))
}

/// Replaces the content of a queued message; returns whether it exists in that session.
pub fn update_queued_turn(
    tx: &Tx<'_>,
    session_id: &str,
    id: &str,
    content: &QueuedContent,
) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached(
            "UPDATE agent_queue SET content_json = ?3 WHERE id = ?2 AND session_id = ?1",
        )?
        .execute(params![session_id, id, serde_json::to_string(content)?])?
        > 0)
}

/// Puts `content` back at the front of the session's queue (a message whose start failed, a
/// steer the run did not take). Never refused for a full queue: nothing the user wrote is lost.
pub fn requeue_front(
    tx: &Tx<'_>,
    session_id: &str,
    content: &QueuedContent,
) -> Result<(), StorageError> {
    tx.prepare_cached("UPDATE agent_queue SET ord = ord + 1 WHERE session_id = ?1")?
        .execute(params![session_id])?;
    tx.prepare_cached(
        "INSERT INTO agent_queue (id, session_id, ord, content_json, created_ms)
             VALUES (?1, ?2, 0, ?3, ?4)",
    )?
    .execute(params![
        format!("aq_{}", uuid_v4()),
        session_id,
        serde_json::to_string(content)?,
        now_ms()
    ])?;
    Ok(())
}

pub fn sessions_with_queue(connection: &Connection) -> Result<Vec<String>, StorageError> {
    let mut statement = connection
        .prepare_cached("SELECT DISTINCT session_id FROM agent_queue ORDER BY session_id")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Removes a queued message and closes the gap; returns whether it existed in that session.
pub fn remove_queued_turn(tx: &Tx<'_>, session_id: &str, id: &str) -> Result<bool, StorageError> {
    let removed = tx
        .prepare_cached("DELETE FROM agent_queue WHERE id = ?2 AND session_id = ?1")?
        .execute(params![session_id, id])?
        > 0;
    if removed {
        renumber(tx, session_id)?;
    }
    Ok(removed)
}

/// Removes queued message `id` of the chat and returns it, in one transaction.
pub fn take_queued_turn(
    tx: &Tx<'_>,
    session_id: &str,
    id: &str,
) -> Result<Option<QueuedTurn>, StorageError> {
    let Some(turn) = list(tx, session_id)?.into_iter().find(|turn| turn.id == id) else {
        return Ok(None);
    };
    tx.prepare_cached("DELETE FROM agent_queue WHERE id = ?1")?
        .execute(params![turn.id])?;
    renumber(tx, session_id)?;
    Ok(Some(turn))
}

/// Empties a session's queue; returns how many messages it held.
pub fn clear_queue(tx: &Tx<'_>, session_id: &str) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM agent_queue WHERE session_id = ?1")?
        .execute(params![session_id])?)
}

/// A session's queued messages, first to run first.
pub fn list_queue(
    connection: &Connection,
    session_id: &str,
) -> Result<Vec<QueuedTurn>, StorageError> {
    list(connection, session_id)
}

/// Removes and returns the message that runs next, closing the gap.
pub fn pop_queue_front(tx: &Tx<'_>, session_id: &str) -> Result<Option<QueuedTurn>, StorageError> {
    let Some(front) = list(tx, session_id)?.into_iter().next() else {
        return Ok(None);
    };
    tx.prepare_cached("DELETE FROM agent_queue WHERE id = ?1")?
        .execute(params![front.id])?;
    renumber(tx, session_id)?;
    Ok(Some(front))
}
