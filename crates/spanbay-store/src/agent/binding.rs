//! The SpanBay workspace and environment an agent chat is bound to: reads and writes
//! `agent_sessions.spanbay_workspace_id` and `spanbay_environment_id`, the scope the
//! SpanBay-native tools act in whichever workspace the user has open when a call runs.

use rusqlite::{Connection, OptionalExtension, params};

use crate::{StorageError, Tx};

/// The SpanBay scope of one chat, fixed when the chat started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanBayBinding {
    /// The workspace the chat acts in.
    pub workspace_id: String,
    /// The environment that was active then (the default of `send_request`), if any.
    pub environment_id: Option<String>,
}

/// Binds the session to a SpanBay workspace and, optionally, its active environment;
/// `None` clears the binding. Returns whether the session exists.
pub fn set_session_spanbay_binding(
    tx: &Tx<'_>,
    session_id: &str,
    binding: Option<&SpanBayBinding>,
) -> Result<bool, StorageError> {
    let changed = tx.execute(
        "UPDATE agent_sessions
         SET spanbay_workspace_id = ?2, spanbay_environment_id = ?3
         WHERE id = ?1",
        params![
            session_id,
            binding.map(|binding| binding.workspace_id.as_str()),
            binding.and_then(|binding| binding.environment_id.as_deref()),
        ],
    )?;

    Ok(changed > 0)
}

/// The number of chats bound to the workspace, counting only top-level chats outside the trash
/// (the ones the chat list shows).
pub fn count_bound_sessions(
    connection: &Connection,
    workspace_id: &str,
) -> Result<usize, StorageError> {
    let count: i64 = connection
        .prepare_cached(
            "SELECT COUNT(*) FROM agent_sessions
             WHERE spanbay_workspace_id = ?1
               AND parent_session_id IS NULL AND deleted_at_ms IS NULL",
        )?
        .query_row(params![workspace_id], |row| row.get(0))?;

    Ok(usize::try_from(count).unwrap_or_default())
}

/// The SpanBay scope of the session; `None` when the session is unbound or unknown.
pub fn session_spanbay_binding(
    connection: &Connection,
    session_id: &str,
) -> Result<Option<SpanBayBinding>, StorageError> {
    let row = connection
        .query_row(
            "SELECT spanbay_workspace_id, spanbay_environment_id
             FROM agent_sessions WHERE id = ?1",
            params![session_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()?;

    Ok(row.and_then(|(workspace_id, environment_id)| {
        workspace_id.map(|workspace_id| SpanBayBinding {
            workspace_id,
            environment_id,
        })
    }))
}
