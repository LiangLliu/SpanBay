//! Bulk reads and re-linking for the Requests pane: the whole tree as small summaries, and the
//! request-to-folder links a folder delete drops (`requests.folder_id` is `ON DELETE SET NULL`).

use rusqlite::{Connection, params};

use spanbay_model::ai_request::RequestMode;
use spanbay_model::hierarchy::SidebarRequest;
use spanbay_model::models::{CollectionId, FolderId, RequestId, WorkspaceId};

use super::super::requests::http_method_from_storage;
use crate::{StorageError, Tx};

/// Reads just the fields shown or searched in the Requests sidebar, with full URLs.
pub fn list_request_sidebar_rows(
    connection: &Connection,
    workspace_id: &WorkspaceId,
) -> Result<Vec<SidebarRequest>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT id, collection_id, folder_id, name, method, mode, url, agent_touched_ms
         FROM requests WHERE workspace_id = ?1
         ORDER BY position ASC, created_at ASC, id ASC",
    )?;
    let rows = statement.query_map(params![workspace_id.as_str()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, Option<i64>>(7)?,
        ))
    })?;
    let mut requests = Vec::new();
    for row in rows {
        let (id, collection_id, folder_id, name, method, mode, url, agent_touched_ms) = row?;
        requests.push(SidebarRequest {
            method: http_method_from_storage(&id, &method)?,
            mode: RequestMode::parse(&mode).unwrap_or_default(),
            id,
            collection_id,
            folder_id,
            name,
            url,
            agent_touched_ms,
        });
    }
    Ok(requests)
}

/// The requests of a collection that sit in a folder, paired with that folder: what a folder
/// delete is about to unlink.
pub fn folder_request_links(
    connection: &Connection,
    workspace_id: &WorkspaceId,
    collection_id: &CollectionId,
) -> Result<Vec<(RequestId, FolderId)>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT id, folder_id FROM requests
         WHERE workspace_id = ?1 AND collection_id = ?2 AND folder_id IS NOT NULL
         ORDER BY position ASC, created_at ASC, id ASC",
    )?;
    let rows = statement.query_map(
        params![workspace_id.as_str(), collection_id.as_str()],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut links = Vec::new();
    for row in rows {
        let (request_id, folder_id) = row?;
        links.push((RequestId::new(request_id)?, FolderId::new(folder_id)?));
    }
    Ok(links)
}

/// Puts a request that now sits at the collection root back into `folder_id`; returns whether
/// it did. Nothing changes when the request is gone, moved elsewhere, or is not in the
/// folder's collection.
pub fn relink_request_folder(
    tx: &Tx<'_>,
    workspace_id: &WorkspaceId,
    request_id: &RequestId,
    folder_id: &FolderId,
) -> Result<bool, StorageError> {
    let changed = tx
        .prepare_cached(
            "UPDATE requests SET folder_id = ?3,
                    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE workspace_id = ?1 AND id = ?2 AND folder_id IS NULL
               AND collection_id = (SELECT collection_id FROM folders WHERE id = ?3)",
        )?
        .execute(params![
            workspace_id.as_str(),
            request_id.as_str(),
            folder_id.as_str()
        ])?;
    Ok(changed > 0)
}
