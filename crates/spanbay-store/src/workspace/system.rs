//! Read-only aggregate queries for the system use-cases: the request and mock-server counts of a
//! workspace (indexed `COUNT(*)`, no row payload is read) and the folders the chats are bound to
//! (what `reveal_path` may open).

use rusqlite::{Connection, params};

use crate::StorageError;

/// Returns `(request_count, mock_server_count)` for `workspace_id` using indexed `COUNT(*)`
/// queries without reading or deserializing row payloads.
pub fn count_workspace_items(
    connection: &Connection,
    workspace_id: &str,
) -> Result<(usize, usize), StorageError> {
    let req_count: i64 = connection
        .prepare_cached("SELECT COUNT(*) FROM requests WHERE workspace_id = ?1")?
        .query_row(params![workspace_id], |row| row.get(0))?;
    let mock_count: i64 = connection
        .prepare_cached("SELECT COUNT(*) FROM mock_servers WHERE workspace_id = ?1")?
        .query_row(params![workspace_id], |row| row.get(0))?;
    Ok((
        usize::try_from(req_count).unwrap_or(0),
        usize::try_from(mock_count).unwrap_or(0),
    ))
}

/// The distinct folders chats are bound to (each chat's `workspace_dir`).
pub fn agent_session_folders(connection: &Connection) -> Result<Vec<String>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT DISTINCT workspace_dir FROM agent_sessions
         WHERE workspace_dir IS NOT NULL AND workspace_dir <> ''",
    )?;
    let folders = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(folders)
}

#[cfg(test)]
mod tests;
