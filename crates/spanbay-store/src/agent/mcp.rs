//! MCP servers: the configuration rows and the review baseline of a server that arrived through
//! sync or import.

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_model::agent::AgentMcpServer;
use spanbay_model::agent::mcp::McpTransportConfig;

use crate::{StorageError, Tx};

/// The review baseline of an MCP server that arrived through sync or import and was not saved by
/// the user yet.
pub const MCP_REVIEW_PENDING: &str = "pending";

#[cfg(test)]
mod tests;

/// Ordered by name, then id.
pub fn list_agent_mcp_servers(
    connection: &Connection,
) -> Result<Vec<AgentMcpServer>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT id, name, transport_json, enabled, trusted, updated_at_ms
         FROM agent_mcp_servers ORDER BY name, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, bool>(3)?,
            row.get::<_, bool>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    let mut servers = Vec::new();
    for row in rows {
        let (id, name, transport_json, enabled, trusted, updated_at_ms) = row?;
        servers.push(AgentMcpServer {
            id,
            name,
            transport: serde_json::from_str::<McpTransportConfig>(&transport_json)?,
            enabled,
            trusted,
            updated_at_ms,
        });
    }
    Ok(servers)
}

/// The configuration fingerprint the user last saved `id` with, [`MCP_REVIEW_PENDING`] for a
/// server that arrived through sync or import, `None` when none was recorded yet.
pub fn mcp_review_baseline(
    connection: &Connection,
    id: &str,
) -> Result<Option<String>, StorageError> {
    Ok(connection
        .query_row(
            "SELECT review_fingerprint FROM agent_mcp_servers WHERE id = ?1",
            params![id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// Records the fingerprint of the configuration the user reviewed (saved), or
/// [`MCP_REVIEW_PENDING`]; returns whether the server exists.
pub fn set_mcp_review_baseline(
    tx: &Tx<'_>,
    id: &str,
    fingerprint: &str,
) -> Result<bool, StorageError> {
    Ok(tx.execute(
        "UPDATE agent_mcp_servers SET review_fingerprint = ?2 WHERE id = ?1",
        params![id, fingerprint],
    )? > 0)
}

/// Saves `server`, atomically updating `review_fingerprint` when `review_fingerprint` is
/// `Some` (leaving an existing server's `review_fingerprint` untouched when `None`).
pub fn save_agent_mcp_server_with_review(
    tx: &Tx<'_>,
    server: &AgentMcpServer,
    review_fingerprint: Option<&str>,
) -> Result<(), StorageError> {
    tx.execute(
        "
        INSERT INTO agent_mcp_servers (id, name, transport_json, enabled, trusted, updated_at_ms, review_fingerprint)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            transport_json = excluded.transport_json,
            enabled = excluded.enabled,
            trusted = excluded.trusted,
            updated_at_ms = excluded.updated_at_ms,
            review_fingerprint = COALESCE(excluded.review_fingerprint, agent_mcp_servers.review_fingerprint)
        ",
        params![
            server.id,
            server.name,
            serde_json::to_string(&server.transport)?,
            server.enabled,
            server.trusted,
            server.updated_at_ms,
            review_fingerprint,
        ],
    )?;
    Ok(())
}

pub fn save_agent_mcp_server(tx: &Tx<'_>, server: &AgentMcpServer) -> Result<(), StorageError> {
    save_agent_mcp_server_with_review(tx, server, None)
}

/// Deletes an MCP server; returns whether it existed.
pub fn delete_agent_mcp_server(tx: &Tx<'_>, id: &str) -> Result<bool, StorageError> {
    Ok(tx.execute("DELETE FROM agent_mcp_servers WHERE id = ?1", params![id])? > 0)
}
