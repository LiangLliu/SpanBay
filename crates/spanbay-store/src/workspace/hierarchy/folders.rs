//! Folder CRUD, parent cycle checks and cross-collection subtree moves.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_model::models::{AuthConfig, CollectionId, Folder, FolderId, WorkspaceId};

use crate::{PlacementFault, StorageError, Tx};

/// Upserts a folder after rejecting collection changes, missing parents, and parent cycles.
pub fn save_folder(tx: &Tx<'_>, folder: &Folder) -> Result<(), StorageError> {
    ensure_collection_unchanged(tx, folder)?;
    ensure_parent_chain(tx, folder)?;
    upsert_folder_row(tx, folder)
}

/// Upserts a folder whose parent chain and collection membership were already verified in
/// memory during an atomic collection import.
pub(super) fn save_folder_imported(tx: &Tx<'_>, folder: &Folder) -> Result<(), StorageError> {
    upsert_folder_row(tx, folder)
}

fn upsert_folder_row(tx: &Tx<'_>, folder: &Folder) -> Result<(), StorageError> {
    let changed = tx
        .prepare_cached(
            "
            INSERT INTO folders (
                id, collection_id, parent_folder_id, name, description, auth_json,
                pre_request_script, test_script, position, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
            ON CONFLICT(id) DO UPDATE SET
                collection_id = excluded.collection_id,
                parent_folder_id = excluded.parent_folder_id,
                name = excluded.name,
                description = excluded.description,
                auth_json = excluded.auth_json,
                pre_request_script = excluded.pre_request_script,
                test_script = excluded.test_script,
                position = excluded.position,
                updated_at = excluded.updated_at
            WHERE folders.collection_id = excluded.collection_id
            ",
        )?
        .execute(params![
            folder.id.as_str(),
            folder.collection_id.as_str(),
            folder.parent_folder_id.as_ref().map(FolderId::as_str),
            folder.name,
            folder.description,
            serde_json::to_string(&folder.auth)?,
            folder.pre_request_script,
            folder.test_script,
            folder.position,
        ])?;
    if changed == 0 {
        ensure_collection_unchanged(tx, folder)?;
    }
    Ok(())
}

/// Rejects a save that would change an existing folder's collection: a folder id of another
/// workspace is an ownership clash, anything else is an invalid move.
fn ensure_collection_unchanged(
    connection: &Connection,
    folder: &Folder,
) -> Result<(), StorageError> {
    let existing_collection: Option<String> = connection
        .prepare_cached("SELECT collection_id FROM folders WHERE id = ?1")?
        .query_row(params![folder.id.as_str()], |row| row.get(0))
        .optional()?;
    if let Some(existing_collection) = existing_collection
        .as_deref()
        .filter(|id| *id != folder.collection_id.as_str())
    {
        let target_workspace = collection_workspace_id(connection, folder.collection_id.as_str())?;
        if target_workspace.is_some()
            && collection_workspace_id(connection, existing_collection)? != target_workspace
        {
            return Err(StorageError::ItemWorkspaceMismatch {
                kind: "folder",
                id: folder.id.as_str().to_owned(),
            });
        }
        return Err(StorageError::InvalidFolderMove {
            reason: "a folder cannot change its collection".into(),
            fault: PlacementFault::Invalid,
        });
    }
    Ok(())
}

/// Walks the parent chain of `folder`: every parent must exist in the same collection and
/// the chain must not loop back.
fn ensure_parent_chain(connection: &Connection, folder: &Folder) -> Result<(), StorageError> {
    let mut parent_id = folder.parent_folder_id.clone();
    let mut seen = HashSet::new();
    while let Some(id) = parent_id {
        if id == folder.id || !seen.insert(id.clone()) {
            return Err(StorageError::InvalidFolderMove {
                reason: "parent folder would create or contain a cycle".into(),
                fault: PlacementFault::Invalid,
            });
        }
        let parent: Option<(String, Option<String>)> = connection
            .prepare_cached("SELECT collection_id, parent_folder_id FROM folders WHERE id = ?1")?
            .query_row(params![id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((collection_id, next_parent)) = parent else {
            return Err(StorageError::InvalidFolderMove {
                reason: format!("parent folder {} was not found", id.as_str()),
                fault: PlacementFault::NotFound,
            });
        };
        if collection_id != folder.collection_id.as_str() {
            return Err(StorageError::InvalidFolderMove {
                reason: "parent folder must belong to the same collection".into(),
                fault: PlacementFault::Conflict,
            });
        }
        parent_id = next_parent.map(FolderId::new).transpose()?;
    }
    Ok(())
}

/// Loads one folder of a workspace, or `None` when it does not exist there.
pub fn get_folder(
    connection: &Connection,
    workspace_id: &WorkspaceId,
    id: &FolderId,
) -> Result<Option<Folder>, StorageError> {
    let row = connection
        .prepare_cached(
            "
            SELECT id, collection_id, parent_folder_id, name, description, auth_json,
                   pre_request_script, test_script, position
            FROM folders
            WHERE id = ?2
              AND collection_id IN (SELECT id FROM collections WHERE workspace_id = ?1)
            ",
        )?
        .query_row(
            params![workspace_id.as_str(), id.as_str()],
            stored_folder_row,
        )
        .optional()?;

    row.map(StoredFolder::into_domain).transpose()
}

/// Lists a workspace collection's folders ordered by position, creation time, and id.
///
/// A collection that is unknown or belongs to another workspace has no folders here.
pub fn list_folders(
    connection: &Connection,
    workspace_id: &WorkspaceId,
    collection_id: &CollectionId,
) -> Result<Vec<Folder>, StorageError> {
    let mut statement = connection.prepare_cached(
        "
        SELECT id, collection_id, parent_folder_id, name, description, auth_json,
               pre_request_script, test_script, position
        FROM folders
        WHERE collection_id = ?2
          AND collection_id IN (SELECT id FROM collections WHERE workspace_id = ?1)
        ORDER BY position ASC, created_at ASC, id ASC
        ",
    )?;
    let rows = statement.query_map(
        params![workspace_id.as_str(), collection_id.as_str()],
        stored_folder_row,
    )?;

    let mut folders = Vec::new();
    for row in rows {
        folders.push(row?.into_domain()?);
    }

    Ok(folders)
}

/// Lists all folders across every collection of `workspace_id`, ordered by collection position
/// and folder position.
pub fn list_workspace_folders(
    connection: &Connection,
    workspace_id: &WorkspaceId,
) -> Result<Vec<Folder>, StorageError> {
    let mut statement = connection.prepare_cached(
        "
        SELECT f.id, f.collection_id, f.parent_folder_id, f.name, f.description, f.auth_json,
               f.pre_request_script, f.test_script, f.position
        FROM folders f
        JOIN collections c ON c.id = f.collection_id
        WHERE c.workspace_id = ?1
        ORDER BY c.position ASC, c.created_at ASC, c.id ASC,
                 f.position ASC, f.created_at ASC, f.id ASC
        ",
    )?;
    let rows = statement.query_map(params![workspace_id.as_str()], stored_folder_row)?;
    let mut folders = Vec::new();
    for row in rows {
        folders.push(row?.into_domain()?);
    }
    Ok(folders)
}

/// Deletes a workspace's folder by id; returns whether a row was removed.
pub fn delete_folder(
    tx: &Tx<'_>,
    workspace_id: &WorkspaceId,
    id: &FolderId,
) -> Result<bool, StorageError> {
    let affected_rows = tx
        .prepare_cached(
            "
            DELETE FROM folders
            WHERE id = ?2
              AND collection_id IN (SELECT id FROM collections WHERE workspace_id = ?1)
            ",
        )?
        .execute(params![workspace_id.as_str(), id.as_str()])?;

    Ok(affected_rows > 0)
}

/// Workspace that owns a collection, or `None` when the collection does not exist.
pub fn collection_workspace_id(
    connection: &Connection,
    collection_id: &str,
) -> Result<Option<WorkspaceId>, StorageError> {
    connection
        .prepare_cached("SELECT workspace_id FROM collections WHERE id = ?1")?
        .query_row(params![collection_id], |row| row.get::<_, String>(0))
        .optional()?
        .map(WorkspaceId::new)
        .transpose()
        .map_err(StorageError::from)
}

struct StoredFolder {
    id: String,
    collection_id: String,
    parent_folder_id: Option<String>,
    name: String,
    description: String,
    auth_json: String,
    pre_request_script: String,
    test_script: String,
    position: i64,
}

fn stored_folder_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredFolder> {
    Ok(StoredFolder {
        id: row.get(0)?,
        collection_id: row.get(1)?,
        parent_folder_id: row.get(2)?,
        name: row.get(3)?,
        description: row.get(4)?,
        auth_json: row.get(5)?,
        pre_request_script: row.get(6)?,
        test_script: row.get(7)?,
        position: row.get(8)?,
    })
}

impl StoredFolder {
    fn into_domain(self) -> Result<Folder, StorageError> {
        let mut folder = Folder::new(&self.id, &self.collection_id, &self.name)?;
        if let Some(parent_folder_id) = self.parent_folder_id {
            folder = folder.with_parent(parent_folder_id)?;
        }
        folder.description = self.description;
        folder.auth = serde_json::from_str::<AuthConfig>(&self.auth_json)?;
        folder.pre_request_script = self.pre_request_script;
        folder.test_script = self.test_script;
        folder.position = self.position;
        Ok(folder)
    }
}
