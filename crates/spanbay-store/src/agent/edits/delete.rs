//! Deleting a message with every later one, and the preview of what that removes.

use rusqlite::{Connection, params};

use spanbay_base::time::now_ms;
use spanbay_model::agent::MessageDeletion;

use crate::agent::messages::touch_session;
use crate::{StorageError, Tx};

/// The ids of `first` and every later message of `session_id`; empty when `first` is not a
/// message of it.
fn suffix_ids(
    connection: &Connection,
    session_id: &str,
    first: &str,
) -> Result<Vec<String>, StorageError> {
    connection
        .prepare_cached(
            "SELECT id FROM agent_messages
             WHERE session_id = ?1
               AND seq >= (SELECT seq FROM agent_messages WHERE id = ?2 AND session_id = ?1)
             ORDER BY seq",
        )?
        .query_map(params![session_id, first], |row| row.get(0))?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// What deleting `ids` removes besides the messages: the ids of the runs that would be left with
/// no message, and the audit and journal rows that go with messages and runs.
fn deletion_effects(
    connection: &Connection,
    session_id: &str,
    ids_json: &str,
) -> Result<(Vec<String>, MessageDeletion), StorageError> {
    let runs: Vec<String> = connection
        .prepare_cached(
            "SELECT DISTINCT m.run_id FROM agent_messages m
             WHERE m.id IN (SELECT value FROM json_each(?1)) AND m.run_id IS NOT NULL
               AND NOT EXISTS (
                   SELECT 1 FROM agent_messages o WHERE o.run_id = m.run_id
                     AND o.id NOT IN (SELECT value FROM json_each(?1)))",
        )?
        .query_map(params![ids_json], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let runs_json = serde_json::to_string(&runs)?;
    let count = |sql: &str| -> Result<usize, StorageError> {
        let n: i64 =
            connection.query_row(sql, params![session_id, ids_json, runs_json], |row| {
                row.get(0)
            })?;
        Ok(usize::try_from(n).unwrap_or(0))
    };
    let tool_calls = count(
        "SELECT COUNT(*) FROM agent_tool_calls
         WHERE session_id = ?1
           AND (message_id IN (SELECT value FROM json_each(?2))
                OR run_id IN (SELECT value FROM json_each(?3)))",
    )?;
    let file_changes = count(
        "SELECT COUNT(*) FROM agent_file_changes
         WHERE session_id = ?1 AND run_id IN (SELECT value FROM json_each(?3))",
    )?;
    let pending_file_changes = count(
        "SELECT COUNT(*) FROM agent_file_changes
         WHERE session_id = ?1
           AND run_id IN (SELECT value FROM json_each(?3))
           AND status IN ('pending', 'conflict')",
    )?;
    let deletion = MessageDeletion {
        messages: serde_json::from_str::<Vec<String>>(ids_json)?.len(),
        runs: runs.len(),
        tool_calls,
        file_changes,
        pending_file_changes,
    };
    Ok((runs, deletion))
}

/// Deletes the messages `ids_json` and the runs `runs_json` (JSON arrays of ids) with the
/// tool-call and file-change rows that go with them.
fn delete_rows(
    tx: &Tx<'_>,
    session_id: &str,
    ids_json: &str,
    runs_json: &str,
) -> Result<(), StorageError> {
    tx.execute(
        "DELETE FROM agent_tool_calls
         WHERE session_id = ?1
           AND (message_id IN (SELECT value FROM json_each(?2))
                OR run_id IN (SELECT value FROM json_each(?3)))",
        params![session_id, ids_json, runs_json],
    )?;
    tx.execute(
        "DELETE FROM agent_file_changes
         WHERE session_id = ?1 AND run_id IN (SELECT value FROM json_each(?2))",
        params![session_id, runs_json],
    )?;
    tx.execute(
        "DELETE FROM agent_messages WHERE id IN (SELECT value FROM json_each(?1))",
        params![ids_json],
    )?;
    tx.execute(
        "DELETE FROM agent_runs WHERE id IN (SELECT value FROM json_each(?1))",
        params![runs_json],
    )?;
    Ok(())
}

/// What [`delete_message`] would remove, or `None` when `message_id` is not a
/// message of the session.
pub fn preview_message_deletion(
    connection: &Connection,
    session_id: &str,
    message_id: &str,
) -> Result<Option<MessageDeletion>, StorageError> {
    let ids = suffix_ids(connection, session_id, message_id)?;
    if ids.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        deletion_effects(connection, session_id, &serde_json::to_string(&ids)?)?.1,
    ))
}

/// Deletes a message with every later message, the runs left without any message and the
/// tool-call and file-change rows of those (the files on disk stay), in one transaction. Returns
/// what was removed, or `None` when `message_id` is not a message of the session.
pub fn delete_message(
    tx: &Tx<'_>,
    session_id: &str,
    message_id: &str,
) -> Result<Option<MessageDeletion>, StorageError> {
    let ids = suffix_ids(tx, session_id, message_id)?;
    if ids.is_empty() {
        return Ok(None);
    }
    let ids_json = serde_json::to_string(&ids)?;
    let (runs, effects) = deletion_effects(tx, session_id, &ids_json)?;
    delete_rows(tx, session_id, &ids_json, &serde_json::to_string(&runs)?)?;
    touch_session(tx, session_id, now_ms())?;
    Ok(Some(effects))
}
