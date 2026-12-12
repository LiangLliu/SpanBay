//! Requests-pane use-cases: the workspace tree in one call, single reads, deletes with undo.
//!
//! Single responsibility: everything the collection tree needs that is not a plain save. A
//! delete lifts the removed subtree (a deleted collection's secret variable values included) into
//! the in-memory `DeleteUndoStore` for up to 60 s, as for environments, and `restore_deleted`
//! writes it back. Folder deletes cascade to subfolders but
//! only unlink their requests (`folder_id` is `ON DELETE SET NULL`); a restore re-links them.
//! A collection delete removes everything below it. The history rows that pointed at a deleted
//! request lose that link (`ON DELETE SET NULL`) for good.

use std::collections::HashSet;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use spanbay_app_state::AppState;
use spanbay_app_state::undo_store::{DeletedSubtree, Held, UndoToken};
use spanbay_base::error::AppError;
use spanbay_model::{Collection, CollectionId, Folder, FolderId, Request, RequestId, WorkspaceId};
use spanbay_store::{StorageError, workspace, write};

use super::ensure_workspace_exists;

/// What a delete removed, and what a restore brought back or failed to bring back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeletedKind {
    /// A single request.
    Request,
    /// A folder (with its subfolders).
    Folder,
    /// A collection (with everything below it).
    Collection,
    /// A mock server definition (a restore leaves it stopped).
    MockServer,
    /// A flow with its stored run summaries.
    Flow,
}

/// One thing a restore could not bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreFailureDto {
    /// Id of the request, folder or collection.
    pub id: String,
    /// What the id names.
    pub kind: DeletedKind,
    /// Why it failed (an id already taken, a parent that is gone, a storage error).
    pub message: String,
}

/// The outcome of `restore_deleted`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReportDto {
    /// Ids brought back: the collection, its folders and requests, or the folders and the
    /// requests that were re-linked into them, or the request.
    pub restored: Vec<String>,
    /// Everything that could not be brought back.
    pub failed: Vec<RestoreFailureDto>,
}

fn not_found(kind: &str, id: &str, workspace_id: &str) -> AppError {
    AppError::not_found(format!("{kind} {id} not found in workspace {workspace_id}"))
}

/// `seeds` followed by every folder of `all` below them, parents before children.
fn parents_first(all: &[Folder], seeds: Vec<Folder>) -> Vec<Folder> {
    let mut ordered = seeds;
    let mut next = 0;
    while next < ordered.len() {
        let parent = ordered[next].id.clone();
        ordered.extend(
            all.iter()
                .filter(|folder| folder.parent_folder_id.as_ref() == Some(&parent))
                .cloned(),
        );
        next += 1;
    }
    ordered
}

/// Reads what deleting `id` removes, then deletes it, in the caller's transaction, so nothing
/// changes in between.
fn capture_and_delete(
    tx: &spanbay_store::Tx<'_>,
    workspace: &WorkspaceId,
    kind: DeletedKind,
    id: &str,
) -> Result<Option<Held>, AppError> {
    match kind {
        DeletedKind::Request => {
            let request_id = RequestId::new(id)?;
            let Some(request) = workspace::get_request(tx, workspace, &request_id)? else {
                return Ok(None);
            };
            workspace::delete_request(tx, workspace, &request_id)?;
            Ok(Some(Held::Request(Box::new(request))))
        }
        DeletedKind::Folder => {
            let folder_id = FolderId::new(id)?;
            let Some(root) = workspace::get_folder(tx, workspace, &folder_id)? else {
                return Ok(None);
            };
            let all = workspace::list_folders(tx, workspace, &root.collection_id)?;
            let collection_id = root.collection_id.clone();
            let folders = parents_first(&all, vec![root]);
            let removed: HashSet<&FolderId> = folders.iter().map(|folder| &folder.id).collect();
            let links = workspace::folder_request_links(tx, workspace, &collection_id)?
                .into_iter()
                .filter(|(_, folder)| removed.contains(folder))
                .collect();
            workspace::delete_folder(tx, workspace, &folder_id)?;
            Ok(Some(Held::Folder { folders, links }))
        }
        DeletedKind::Collection => {
            let collection_id = CollectionId::new(id)?;
            let Some(collection) = workspace::get_collection(tx, workspace, &collection_id)? else {
                return Ok(None);
            };
            let all = workspace::list_folders(tx, workspace, &collection_id)?;
            let roots = all
                .iter()
                .filter(|folder| folder.parent_folder_id.is_none())
                .cloned()
                .collect();
            let folders = parents_first(&all, roots);
            let requests =
                workspace::list_requests_by_collection(tx, workspace.as_str(), &collection_id)?
                    .into_iter()
                    .filter(|request| request.collection_id.as_ref() == Some(&collection_id))
                    .collect();
            workspace::delete_collection(tx, workspace, &collection_id)?;
            Ok(Some(Held::Collection {
                collection: Box::new(collection),
                folders,
                requests,
            }))
        }
        DeletedKind::MockServer => {
            let Some(server) =
                workspace::get_mock_server(tx, id)?.filter(|s| &s.workspace_id == workspace)
            else {
                return Ok(None);
            };
            workspace::delete_mock_server(tx, id, workspace.as_str())?;
            Ok(Some(Held::MockServer(Box::new(server))))
        }
        DeletedKind::Flow => {
            let Some(flow) = workspace::get_flow(tx, id)?.filter(|f| &f.workspace_id == workspace)
            else {
                return Ok(None);
            };
            let runs = workspace::list_flow_runs(tx, id)?;
            workspace::delete_flow(tx, id, workspace.as_str())?;
            Ok(Some(Held::Flow {
                flow: Box::new(flow),
                runs,
            }))
        }
    }
}

/// Deletes a request, folder or collection of the workspace and holds it from `now`. An unknown
/// id, or one owned by another workspace, is `NotFound` and leaves every row untouched.
pub(crate) fn delete_at(
    state: &AppState,
    workspace_id: &str,
    kind: DeletedKind,
    id: &str,
    now: Instant,
) -> Result<UndoToken, AppError> {
    let workspace = WorkspaceId::new(workspace_id)?;
    state.delete_undo.purge_at(now);
    let held = {
        let store = state.db().conn()?;
        write(&store, |tx| capture_and_delete(tx, &workspace, kind, id))?
    };
    let Some(held) = held else {
        let name = match kind {
            DeletedKind::Request => "request",
            DeletedKind::Folder => "folder",
            DeletedKind::Collection => "collection",
            DeletedKind::MockServer => "mock server",
            DeletedKind::Flow => "flow",
        };
        return Err(not_found(name, id, workspace_id));
    };
    state.sync.notify_changed();
    Ok(state.delete_undo.insert_at(
        now,
        DeletedSubtree {
            workspace_id: workspace,
            held,
        },
    ))
}

pub(crate) fn delete_impl(
    state: &AppState,
    workspace_id: &str,
    kind: DeletedKind,
    id: &str,
) -> Result<UndoToken, AppError> {
    let token = delete_at(state, workspace_id, kind, id, Instant::now())?;
    state.delete_undo.arm_timer();
    Ok(token)
}

/// Deletes a workspace's saved request. The removed request stays restorable
/// ([`restore_deleted_impl`]) for 60 s. An unknown id, or one owned by another workspace, is
/// `NotFound`.
pub fn request_delete_impl(
    state: &AppState,
    workspace_id: String,
    id: String,
) -> Result<UndoToken, AppError> {
    delete_impl(state, &workspace_id, DeletedKind::Request, &id)
}

/// Deletes a workspace's folder with its subfolders; its requests stay and lose the folder.
/// Restorable like [`request_delete_impl`], re-linking the requests.
pub fn folder_delete_impl(
    state: &AppState,
    workspace_id: String,
    id: String,
) -> Result<UndoToken, AppError> {
    delete_impl(state, &workspace_id, DeletedKind::Folder, &id)
}

/// Deletes a workspace's collection with its folders and requests. Restorable like
/// [`request_delete_impl`], with the collection's secret variable values.
pub fn collection_delete_impl(
    state: &AppState,
    workspace_id: String,
    id: String,
) -> Result<UndoToken, AppError> {
    delete_impl(state, &workspace_id, DeletedKind::Collection, &id)
}

/// A stored collection with every folder (parents first) and request, secrets included.
pub(crate) type CollectionSnapshot = (Collection, Vec<Folder>, Vec<Request>);

/// The stored collection `id` as it is now, for an import that rewrites it in place or a copy.
pub(crate) fn snapshot_collection(
    store: &spanbay_store::DbConnection,
    workspace: &WorkspaceId,
    id: &CollectionId,
) -> Result<Option<CollectionSnapshot>, AppError> {
    let Some(collection) = workspace::get_collection(store, workspace, id)? else {
        return Ok(None);
    };
    let all = workspace::list_folders(store, workspace, id)?;
    let roots = all
        .iter()
        .filter(|folder| folder.parent_folder_id.is_none())
        .cloned()
        .collect();
    let folders = parents_first(&all, roots);
    let requests = workspace::list_requests_by_collection(store, workspace.as_str(), id)?
        .into_iter()
        .filter(|request| request.collection_id.as_ref() == Some(id))
        .collect();
    Ok(Some((collection, folders, requests)))
}

/// Holds an import that rewrote a stored collection in place (`before`, from
/// [`snapshot_collection`]) under one token, after deleting the other same-name collections
/// `others` (a "Replace"): `restore_deleted` deletes what the import added, writes `before`
/// back with its ids and brings `others` back. The rewrite is already committed, so a
/// collection of `others` that cannot be removed goes to `warnings` and the token still holds
/// `before` and every collection that was removed. `after` is the collection as the import left
/// it; the restore refuses once it changed. Returns the token and how many of `others` were
/// removed.
#[expect(
    clippy::too_many_arguments,
    reason = "one caller hands over the import's two snapshots and its id lists"
)]
pub(crate) fn hold_update(
    state: &AppState,
    workspace: &WorkspaceId,
    before: CollectionSnapshot,
    after: CollectionSnapshot,
    added_folders: Vec<FolderId>,
    added_requests: Vec<RequestId>,
    others: &[String],
    warnings: &mut Vec<String>,
) -> (UndoToken, usize) {
    let now = Instant::now();
    state.delete_undo.purge_at(now);
    let mut removed = Vec::new();
    match state.db().conn() {
        Ok(store) => {
            for id in others {
                match write(&store, |tx| {
                    capture_and_delete(tx, workspace, DeletedKind::Collection, id)
                }) {
                    Ok(Some(held)) => removed.push(held),
                    Ok(None) => {}
                    Err(error) => warnings.push(format!(
                        "collection {id} could not be replaced: {}",
                        error.message()
                    )),
                }
            }
        }
        // Without a connection none of `others` is removed: each one is reported, like a
        // single failed removal.
        Err(error) => {
            let message = AppError::from(error).message().to_owned();
            warnings.extend(
                others
                    .iter()
                    .map(|id| format!("collection {id} could not be replaced: {message}")),
            );
        }
    }
    let replaced = removed.len();
    let held = |(collection, folders, requests): CollectionSnapshot| {
        Box::new(Held::Collection {
            collection: Box::new(collection),
            folders,
            requests,
        })
    };
    let token = state.delete_undo.insert_at(
        now,
        DeletedSubtree {
            workspace_id: workspace.clone(),
            held: Held::Updated {
                before: held(before),
                after: held(after),
                added_folders,
                added_requests,
                removed,
            },
        },
    );
    state.delete_undo.arm_timer();
    (token, replaced)
}

/// Deletes for good, without the undo hold: used where the removal comes from a sync import, so
/// no secret value is kept in memory for it.
pub fn delete_discarding(
    state: &AppState,
    workspace_id: &str,
    kind: DeletedKind,
    id: &str,
) -> Result<(), AppError> {
    let token = delete_at(state, workspace_id, kind, id, Instant::now())?;
    state.delete_undo.discard(&token.0);
    Ok(())
}

/// Brings back what a delete command's token names. An expired, unknown or foreign-workspace
/// token is `NotFound`. What could not be brought back is in the report; the token stays usable
/// until it expires when nothing at all was restored, and is spent otherwise.
pub fn restore_deleted_impl(
    state: &AppState,
    workspace_id: String,
    token: UndoToken,
) -> Result<RestoreReportDto, AppError> {
    restore_at(state, &workspace_id, &token, Instant::now())
}

pub(crate) fn restore_at(
    state: &AppState,
    workspace_id: &str,
    token: &UndoToken,
    now: Instant,
) -> Result<RestoreReportDto, AppError> {
    let workspace = WorkspaceId::new(workspace_id)?;
    let deleted = state
        .delete_undo
        .peek_at(now, &workspace, &token.0)
        .ok_or_else(|| AppError::not_found("the deleted items can no longer be restored"))?;
    let report = state.db().write(|tx| -> Result<_, AppError> {
        ensure_workspace_exists(tx, workspace.as_str())?;
        Ok(restore(tx, &workspace, &deleted.held))
    })?;
    if !report.restored.is_empty() {
        state.delete_undo.discard(&token.0);
        state.sync.notify_changed();
    }
    Ok(report)
}

/// The text of a storage failure, for a report line.
fn text(error: StorageError) -> String {
    AppError::from(error).message().to_owned()
}

impl RestoreReportDto {
    fn fail(&mut self, id: &str, kind: DeletedKind, message: String) {
        self.failed.push(RestoreFailureDto {
            id: id.to_owned(),
            kind,
            message,
        });
    }
}

const TAKEN: &str = "it already exists";

/// Writes `held` back; a thing that cannot come back is reported and the rest still does.
fn restore(tx: &spanbay_store::Tx<'_>, workspace: &WorkspaceId, held: &Held) -> RestoreReportDto {
    let mut report = RestoreReportDto {
        restored: Vec::new(),
        failed: Vec::new(),
    };
    match held {
        Held::Request(request) => {
            let id = request.id.as_str();
            let result = match workspace::get_request(tx, workspace, &request.id) {
                Ok(Some(_)) => Err(TAKEN.to_owned()),
                Ok(None) => write(tx, |sp| workspace::save_request(sp, request)).map_err(text),
                Err(error) => Err(text(error)),
            };
            match result {
                Ok(()) => report.restored.push(id.to_owned()),
                Err(message) => report.fail(id, DeletedKind::Request, message),
            }
        }
        Held::MockServer(server) => {
            let id = server.id.as_str();
            let result = match workspace::get_mock_server(tx, id) {
                Ok(Some(_)) => Err(TAKEN.to_owned()),
                Ok(None) => write(tx, |sp| workspace::save_mock_server(sp, server)).map_err(text),
                Err(error) => Err(text(error)),
            };
            match result {
                Ok(()) => report.restored.push(id.to_owned()),
                Err(message) => report.fail(id, DeletedKind::MockServer, message),
            }
        }
        Held::Flow { flow, runs } => {
            let id = flow.id.as_str();
            let result = match workspace::get_flow(tx, id) {
                Ok(Some(_)) => Err(TAKEN.to_owned()),
                Ok(None) => write(tx, |sp| {
                    workspace::save_flow(sp, flow)?;
                    // Oldest first, so the retention prune keeps the same newest runs.
                    for run in runs.iter().rev() {
                        workspace::save_flow_run(sp, workspace.as_str(), run)?;
                    }
                    Ok::<_, StorageError>(())
                })
                .map_err(text),
                Err(error) => Err(text(error)),
            };
            match result {
                Ok(()) => report.restored.push(id.to_owned()),
                Err(message) => report.fail(id, DeletedKind::Flow, message),
            }
        }
        Held::Folder { folders, links } => {
            let mut back: HashSet<&FolderId> = HashSet::new();
            for folder in folders {
                let id = folder.id.as_str();
                let result = match workspace::get_folder(tx, workspace, &folder.id) {
                    Ok(Some(_)) => Err(TAKEN.to_owned()),
                    Ok(None) => write(tx, |sp| workspace::save_folder(sp, folder)).map_err(text),
                    Err(error) => Err(text(error)),
                };
                match result {
                    Ok(()) => {
                        back.insert(&folder.id);
                        report.restored.push(id.to_owned());
                    }
                    Err(message) => report.fail(id, DeletedKind::Folder, message),
                }
            }
            for (request_id, folder_id) in links.iter().filter(|(_, folder)| back.contains(folder))
            {
                // A request deleted or moved since stays where it is: that is not a failure.
                match write(tx, |sp| {
                    workspace::relink_request_folder(sp, workspace, request_id, folder_id)
                }) {
                    Ok(true) => report.restored.push(request_id.as_str().to_owned()),
                    Ok(false) => {}
                    Err(error) => {
                        report.fail(request_id.as_str(), DeletedKind::Request, text(error));
                    }
                }
            }
        }
        Held::Collection {
            collection,
            folders,
            requests,
        } => {
            let id = collection.id.as_str();
            // One transaction: a collection comes back whole or not at all.
            let result = match workspace::get_collection(tx, workspace, &collection.id) {
                Ok(Some(_)) => Err(TAKEN.to_owned()),
                Ok(None) => write(tx, |sp| {
                    workspace::save_imported_collection(sp, collection, folders, requests)
                })
                .map_err(text),
                Err(error) => Err(text(error)),
            };
            match result {
                Ok(()) => {
                    report.restored.push(id.to_owned());
                    report
                        .restored
                        .extend(folders.iter().map(|folder| folder.id.as_str().to_owned()));
                    report.restored.extend(
                        requests
                            .iter()
                            .map(|request| request.id.as_str().to_owned()),
                    );
                }
                Err(message) => report.fail(id, DeletedKind::Collection, message),
            }
        }
        Held::Updated {
            before,
            after,
            added_folders,
            added_requests,
            removed,
        } => {
            // Undo puts back the state before the import only while nothing touched the
            // collection since: an edit made after the import is never overwritten.
            if let Held::Collection {
                collection,
                folders,
                requests,
            } = after.as_ref()
            {
                let id = collection.id.as_str();
                match snapshot_collection(tx, workspace, &collection.id) {
                    Ok(Some((now, now_folders, now_requests)))
                        if now == **collection
                            && now_folders == *folders
                            && now_requests == *requests => {}
                    Ok(_) => {
                        report.fail(
                            id,
                            DeletedKind::Collection,
                            "it changed after the import, so the import cannot be undone"
                                .to_owned(),
                        );
                        return report;
                    }
                    Err(error) => {
                        report.fail(id, DeletedKind::Collection, error.message().to_owned());
                        return report;
                    }
                }
            }
            // What the import added goes first; one already deleted by hand is not a failure.
            for id in added_requests {
                if let Err(error) = write(tx, |sp| workspace::delete_request(sp, workspace, id)) {
                    report.fail(id.as_str(), DeletedKind::Request, text(error));
                }
            }
            for id in added_folders {
                if let Err(error) = write(tx, |sp| workspace::delete_folder(sp, workspace, id)) {
                    report.fail(id.as_str(), DeletedKind::Folder, text(error));
                }
            }
            if let Held::Collection {
                collection,
                folders,
                requests,
            } = before.as_ref()
            {
                // Upserts in one transaction: the stored rows keep their ids (and history links).
                match write(tx, |sp| {
                    workspace::save_imported_collection(sp, collection, folders, requests)
                }) {
                    Ok(()) => {
                        report.restored.push(collection.id.as_str().to_owned());
                        report
                            .restored
                            .extend(folders.iter().map(|folder| folder.id.as_str().to_owned()));
                        report.restored.extend(
                            requests
                                .iter()
                                .map(|request| request.id.as_str().to_owned()),
                        );
                    }
                    Err(error) => {
                        report.fail(collection.id.as_str(), DeletedKind::Collection, text(error));
                    }
                }
            }
            for held in removed {
                let part = restore(tx, workspace, held);
                report.restored.extend(part.restored);
                report.failed.extend(part.failed);
            }
        }
    }
    report
}
