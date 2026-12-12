//! Workspace, collection, globals, folder, request and tab-session use-cases.
//!
//! Single responsibility: everything the sidebar and request tree need to read
//! or write saved configuration, with no UI or dialog code involved.

use spanbay_app_state::AppState;
use spanbay_base::crypto::{hex_lower, sha256};
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_model::{
    Collection, CollectionId, EnvironmentVariable, Folder, FolderId, Request, RequestId, Workspace,
    WorkspaceId,
};
use spanbay_store::{
    agent, workspace,
    workspace::{collection_revision, globals_revision},
};

use super::environment_service::{ensure_revision, redact_variables, variables_from_rows};
use super::{
    CollectionDto, GlobalsDto, GlobalsSaveInput, MoveRequestInput, SaveCollectionInput,
    SaveFolderInput, SaveRequestInput, ensure_workspace_exists,
};

/// Fields of a request or folder JSON that are not content: identity, name, placement, order and
/// the read-only markers. Open request tabs follow a rename or move in the tree without reloading
/// (a dirty tab keeps its own name), so renaming, moving or reordering an item does not make an
/// open editor stale.
const NON_CONTENT_FIELDS: [&str; 9] = [
    "id",
    "workspace_id",
    "collection_id",
    "folder_id",
    "parent_folder_id",
    "name",
    "position",
    "agent_touched_ms",
    "revision",
];

/// Sorts JSON object keys recursively so [`content_revision`] is deterministic regardless of
/// `serde_json/preserve_order` feature unification (where `Map::remove` uses `swap_remove`).
fn canonicalize_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map
                .into_iter()
                .map(|(k, v)| (k, canonicalize_json(v)))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            serde_json::Value::Object(entries.into_iter().collect())
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonicalize_json).collect())
        }
        other => other,
    }
}

/// The first 8 bytes (hex) of the SHA-256 of `item`'s JSON without [`NON_CONTENT_FIELDS`]. Stable
/// across launches (a restored tab keeps a valid revision) and equal for equal content. A request
/// or folder holds nothing the UI does not already see, so a plain digest reveals nothing.
fn content_revision(item: &impl serde::Serialize) -> String {
    let mut value = serde_json::to_value(item).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        for key in NON_CONTENT_FIELDS {
            fields.remove(key);
        }
    }
    let canonical = canonicalize_json(value);
    hex_lower(&sha256(canonical.to_string().as_bytes())[..8])
}

/// The revision of a saved request (see [`content_revision`]).
#[must_use]
pub fn request_revision(request: &Request) -> String {
    content_revision(request)
}

/// The revision of a saved folder (see [`content_revision`]).
#[must_use]
pub fn folder_revision(folder: &Folder) -> String {
    content_revision(folder)
}

/// `request` with its revision filled, as the editor reads it.
#[must_use]
pub fn with_request_revision(mut request: Request) -> Request {
    request.revision = Some(request_revision(&request));
    request
}

/// `folder` with its revision filled, as the editor reads it.
#[must_use]
pub fn with_folder_revision(mut folder: Folder) -> Folder {
    folder.revision = Some(folder_revision(&folder));
    folder
}

/// Validates and saves a new workspace.
pub fn workspace_create_impl(
    state: &AppState,
    id: String,
    name: String,
) -> Result<Workspace, AppError> {
    let workspace = Workspace::new(&id, &name)?;
    state
        .db()
        .write(|tx| workspace::save_workspace(tx, &workspace))?;
    state.sync.notify_changed();
    Ok(workspace)
}

/// Creates a workspace named `name` when there is none (a fresh data folder, or one a sync
/// emptied), so the app always has a real workspace to act in. Returns the created workspace;
/// `None` when one already exists. The check and the insert are one transaction.
pub fn workspace_seed_default_impl(
    state: &AppState,
    name: &str,
) -> Result<Option<Workspace>, AppError> {
    let seeded = state.db().write(|tx| -> Result<_, AppError> {
        if workspace::workspace_count(tx)? > 0 {
            return Ok(None);
        }
        let workspace = Workspace::new(prefixed_uuid("ws"), name)?;
        workspace::save_workspace(tx, &workspace)?;
        Ok(Some(workspace))
    })?;
    if seeded.is_some() {
        state.sync.notify_changed();
    }
    Ok(seeded)
}

/// Renames a workspace; `NotFound` when it does not exist, `Validation` for a blank name.
pub fn workspace_rename_impl(
    state: &AppState,
    id: String,
    name: String,
) -> Result<Workspace, AppError> {
    let workspace = Workspace::new(&id, &name)?;
    if !state
        .db()
        .write(|tx| workspace::rename_workspace(tx, &workspace.id, &workspace.name))?
    {
        return Err(AppError::not_found(format!(
            "workspace {} not found",
            workspace.id.as_str()
        )));
    }
    state.sync.notify_changed();
    Ok(workspace)
}

/// The number of chats (top-level, not in the trash) bound to the workspace, for the delete
/// confirmation.
pub fn workspace_bound_chat_count_impl(state: &AppState, id: &str) -> Result<usize, AppError> {
    let store = state.db().conn()?;
    Ok(agent::count_bound_sessions(&store, id)?)
}

/// Lists every workspace.
pub fn workspace_list_impl(state: &AppState) -> Result<Vec<Workspace>, AppError> {
    let store = state.db().conn()?;
    workspace::list_workspaces(&store).map_err(AppError::from)
}

/// Marks a workspace as most recently used.
pub fn workspace_touch_impl(state: &AppState, id: String) -> Result<bool, AppError> {
    let workspace_id = WorkspaceId::new(&id)?;
    Ok(state
        .db()
        .write(|tx| workspace::touch_workspace(tx, &workspace_id))?)
}

/// The message of the `Validation` error refusing to delete the last workspace.
pub const LAST_WORKSPACE_MESSAGE: &str = "cannot delete the last workspace";

/// Deletes a workspace and stops its mock servers (see [`delete_workspace`]). The last workspace
/// is refused with `Validation` ([`LAST_WORKSPACE_MESSAGE`]) and nothing is deleted.
pub fn workspace_delete_impl(state: &AppState, id: String) -> Result<(), AppError> {
    delete_workspace(state, &id, true)
}

/// [`workspace_delete_impl`] for a deletion a sync peer already made: the last workspace is
/// deleted too, and the next start seeds a default one again.
pub fn workspace_delete_synced_impl(state: &AppState, id: String) -> Result<(), AppError> {
    delete_workspace(state, &id, false)
}

/// The ids are listed before the delete (the rows cascade away with the workspace) and the
/// listeners are stopped only after the delete committed and the connection is returned:
/// `MockServerManager::stop` joins a thread, and a failed delete must leave servers running.
fn delete_workspace(state: &AppState, id: &str, keep_last: bool) -> Result<(), AppError> {
    let workspace_id = WorkspaceId::new(id)?;
    let (deleted, server_ids) = state.db().write(|tx| -> Result<_, AppError> {
        if keep_last
            && workspace::workspace_count(tx)? <= 1
            && workspace::get_workspace(tx, &workspace_id)?.is_some()
        {
            return Err(AppError::validation(LAST_WORKSPACE_MESSAGE));
        }
        let server_ids: Vec<String> = workspace::list_mock_servers(tx, workspace_id.as_str())?
            .into_iter()
            .map(|server| server.id)
            .collect();
        let deleted = workspace::delete_workspace(tx, &workspace_id)?;
        Ok((deleted, server_ids))
    })?;
    if !deleted {
        return Err(AppError::not_found(format!(
            "workspace {} not found",
            workspace_id.as_str()
        )));
    }
    for server_id in &server_ids {
        state.mocks.stop(server_id);
    }
    state.sync.notify_changed();
    Ok(())
}

/// Validates and saves a collection unconditionally (see [`collection_save_checked_impl`]).
pub fn collection_save_impl(
    state: &AppState,
    input: SaveCollectionInput,
) -> Result<CollectionDto, AppError> {
    collection_save_checked_impl(state, input, None)
}

/// Validates and saves a collection.
///
/// A secret row without a value keeps the stored value of the variable it names by id (so a
/// renamed key keeps it) or of the same key; the result carries no secret values. With
/// `base_revision` (the `revision` the editor loaded), a stored collection that changed since is
/// refused with `Conflict` (`stale_write`); a collection not stored yet is created.
pub fn collection_save_checked_impl(
    state: &AppState,
    input: SaveCollectionInput,
    base_revision: Option<&str>,
) -> Result<CollectionDto, AppError> {
    let mut collection = Collection::new(&input.id, &input.workspace_id, &input.name)?;
    collection.description = input.description;
    collection.auth = input.auth;
    collection.pre_request_script = input.pre_request_script;
    collection.test_script = input.test_script;
    collection.position = input.position;
    // The revision check and the save are one transaction: another writer cannot slip between.
    state.db().write(|tx| -> Result<(), AppError> {
        ensure_workspace_exists(tx, collection.workspace_id.as_str())?;
        let stored = workspace::get_collection(tx, &collection.workspace_id, &collection.id)?;
        if let (Some(base), Some(stored)) = (base_revision, stored.as_ref()) {
            ensure_revision(Some(&collection_revision(stored)), base, "collection")?;
        }
        let stored_variables = stored.as_ref().map_or(&[][..], |stored| &stored.variables);
        collection.variables = input
            .variables
            .into_iter()
            .map(|row| row.into_domain(collection.id.as_str(), stored_variables))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(workspace::save_collection(tx, &collection)?)
    })?;
    state.sync.notify_changed();
    Ok(CollectionDto::from(&collection))
}

/// Lists the collections of a workspace, secret variable values redacted.
pub fn collection_list_impl(
    state: &AppState,
    workspace_id: String,
) -> Result<Vec<CollectionDto>, AppError> {
    let store = state.db().conn()?;
    let collections = workspace::list_collections(&store, &workspace_id)?;
    Ok(collections.iter().map(CollectionDto::from).collect())
}

/// Validates and saves a folder unconditionally (see [`folder_save_checked_impl`]).
pub fn folder_save_impl(state: &AppState, input: SaveFolderInput) -> Result<Folder, AppError> {
    folder_save_checked_impl(state, input, None)
}

/// Validates and saves a folder; the result carries its new revision. With `base_revision`, a
/// stored folder that changed since is refused with `Conflict` (`stale_write`).
pub fn folder_save_checked_impl(
    state: &AppState,
    input: SaveFolderInput,
    base_revision: Option<&str>,
) -> Result<Folder, AppError> {
    let mut folder = Folder::new(&input.id, &input.collection_id, &input.name)?;
    if let Some(parent_folder_id) = input.parent_folder_id {
        folder = folder.with_parent(parent_folder_id)?;
    }
    folder.description = input.description;
    folder.auth = input.auth;
    folder.pre_request_script = input.pre_request_script;
    folder.test_script = input.test_script;
    folder.position = input.position;

    // The revision check and the save are one transaction: another writer cannot slip between.
    state.db().write(|tx| -> Result<(), AppError> {
        let owner = workspace::collection_workspace_id(tx, folder.collection_id.as_str())?;
        let stored = match &owner {
            Some(owner) => workspace::get_folder(tx, owner, &folder.id)?,
            None => None,
        };
        if let (Some(base), Some(stored)) = (base_revision, stored.as_ref()) {
            ensure_revision(Some(&folder_revision(stored)), base, "folder")?;
        }
        Ok(workspace::save_folder(tx, &folder)?)
    })?;
    state.sync.notify_changed();
    Ok(with_folder_revision(folder))
}

#[cfg(test)]
/// Lists the folders of a workspace's collection; an unknown collection, or one owned by another
/// workspace, is `NotFound`.
pub(crate) fn folder_list_impl(
    state: &AppState,
    workspace_id: String,
    collection_id: String,
) -> Result<Vec<Folder>, AppError> {
    let collection_id = CollectionId::new(&collection_id)?;
    let workspace = WorkspaceId::new(&workspace_id)?;
    let store = state.db().conn()?;
    if workspace::get_collection(&store, &workspace, &collection_id)?.is_none() {
        return Err(AppError::not_found(format!(
            "collection {} not found in workspace {workspace_id}",
            collection_id.as_str()
        )));
    }
    Ok(workspace::list_folders(&store, &workspace, &collection_id)?
        .into_iter()
        .map(with_folder_revision)
        .collect())
}

/// Moves a request to another collection/folder/position.
pub fn request_move_impl(
    state: &AppState,
    input: MoveRequestInput,
) -> Result<Option<Request>, AppError> {
    let workspace_id = WorkspaceId::new(&input.workspace_id)?;
    let request_id = RequestId::new(&input.request_id)?;
    let target_collection_id = input
        .target_collection_id
        .as_deref()
        .map(CollectionId::new)
        .transpose()?;
    let target_folder_id = input
        .target_folder_id
        .as_deref()
        .map(FolderId::new)
        .transpose()?;
    let moved = state.db().write(|tx| {
        workspace::move_request(
            tx,
            &workspace_id,
            &request_id,
            target_collection_id.as_ref(),
            target_folder_id.as_ref(),
            input.position,
        )
    })?;
    state.sync.notify_changed();
    moved.map(Some).ok_or_else(|| {
        AppError::not_found(format!(
            "request {} not found in workspace {}",
            input.request_id, input.workspace_id
        ))
    })
}

fn globals_dto(workspace_id: &WorkspaceId, variables: &[EnvironmentVariable]) -> GlobalsDto {
    GlobalsDto {
        variables: redact_variables(workspace_id.as_str(), variables),
        revision: globals_revision(variables),
    }
}

/// Lists the workspace globals, secret values redacted, with their revision.
pub fn globals_get_impl(state: &AppState, workspace_id: String) -> Result<GlobalsDto, AppError> {
    let workspace_id = WorkspaceId::new(&workspace_id)?;
    let store = state.db().conn()?;
    let variables = workspace::list_global_variables(&store, workspace_id.as_str())?;
    Ok(globals_dto(&workspace_id, &variables))
}

/// Replaces the workspace globals; nothing is stored unless every variable is valid and every
/// key unique. A secret row without a value keeps the stored value of the variable it names by
/// id, or of the same key. With `base_revision`, globals changed since (a script ran
/// `pm.globals.set`) refuse the save with `Conflict`.
pub fn globals_save_impl(
    state: &AppState,
    input: GlobalsSaveInput,
) -> Result<GlobalsDto, AppError> {
    let workspace_id = WorkspaceId::new(&input.workspace_id)?;
    let variables = state.db().write(|tx| -> Result<_, AppError> {
        ensure_workspace_exists(tx, workspace_id.as_str())?;
        let stored = workspace::list_global_variables(tx, workspace_id.as_str())?;
        if let Some(base) = input.base_revision.as_deref() {
            ensure_revision(Some(&globals_revision(&stored)), base, "globals")?;
        }
        let variables = variables_from_rows(input.variables, workspace_id.as_str(), &stored)?;
        workspace::save_global_variables(tx, workspace_id.as_str(), &variables)?;
        Ok(variables)
    })?;
    state.sync.notify_changed();
    Ok(globals_dto(&workspace_id, &variables))
}

/// Loads the serialized open-tab session of a workspace.
pub(crate) fn load_tab_session_impl(
    state: &AppState,
    workspace_id: String,
) -> Result<Option<String>, AppError> {
    let workspace_id = WorkspaceId::new(&workspace_id)?;
    let store = state.db().conn()?;
    workspace::load_tab_session(&store, workspace_id.as_str()).map_err(AppError::from)
}

/// Stores the serialized open-tab session of a workspace.
pub(crate) fn save_tab_session_impl(
    state: &AppState,
    workspace_id: String,
    payload: String,
) -> Result<(), AppError> {
    let workspace_id = WorkspaceId::new(&workspace_id)?;
    state.db().write(|tx| -> Result<(), AppError> {
        ensure_workspace_exists(tx, workspace_id.as_str())?;
        Ok(workspace::save_tab_session(
            tx,
            workspace_id.as_str(),
            &payload,
        )?)
    })
}

/// Builds a validated domain request from the editor input without saving it.
pub(crate) fn request_from_input(input: SaveRequestInput) -> Result<Request, AppError> {
    let mut request = Request::new(&input.id, &input.workspace_id, &input.name, &input.url)?;
    if let Some(collection_id) = input.collection_id {
        request = request.with_collection(collection_id)?;
    }
    if let Some(folder_id) = input.folder_id {
        request = request.with_folder(folder_id)?;
    }

    request.protocol = input.protocol;
    request.method = input.method;
    request.query_params = input.query_params;
    request.path_variables = input.path_variables;
    request.headers = input.headers;
    request.auth = input.auth;
    request.body = input.body;
    request.network_options = input.network_options;
    request.assertions = input.assertions;
    request.description = input.description;
    request.pre_request_script = input.pre_request_script;
    request.test_script = input.test_script;
    request.position = input.position;
    request.mode = input.mode;
    request.ai = input.ai;
    request.normalize_ai();
    request.validate_assertions()?;
    request.validate_ai()?;

    Ok(request)
}

/// Validates and saves a request unconditionally (see [`request_save_checked_impl`]).
pub fn request_save_impl(state: &AppState, input: SaveRequestInput) -> Result<Request, AppError> {
    request_save_checked_impl(state, input, None)
}

/// Validates and saves a request and answers it as stored, with its new revision. An input
/// without `examples` keeps the stored request's examples; one with a list replaces them. With
/// `base_revision` (the `revision` the editor loaded), a stored request whose content changed
/// since (the agent, sync, another tab or a script wrote it) is refused with `Conflict`
/// (`stale_write`) and nothing is written; a request not stored yet is created.
pub fn request_save_checked_impl(
    state: &AppState,
    input: SaveRequestInput,
    base_revision: Option<&str>,
) -> Result<Request, AppError> {
    let mut input = input;
    let examples = input.examples.take();
    let mut request = request_from_input(input)?;
    if let Some(examples) = &examples {
        request.examples.clone_from(examples);
        request.validate_examples()?;
    }
    // From the revision check to the read-back, one transaction: another writer cannot slip
    // between, and the examples kept are the ones stored when the save lands.
    let saved = state.db().write(|tx| -> Result<Request, AppError> {
        ensure_workspace_exists(tx, request.workspace_id.as_str())?;
        if let Some(stored) = workspace::get_request(tx, &request.workspace_id, &request.id)? {
            if let Some(base) = base_revision {
                ensure_revision(Some(&request_revision(&stored)), base, "request")?;
            }
            if examples.is_none() {
                request.examples = stored.examples;
            }
        }
        workspace::save_request(tx, &request)?;
        Ok(workspace::get_request(tx, &request.workspace_id, &request.id)?.unwrap_or(request))
    })?;
    state.sync.notify_changed();
    Ok(with_request_revision(saved))
}

/// Lists the saved requests of a workspace, each with its revision.
pub fn request_list_impl(state: &AppState, workspace_id: String) -> Result<Vec<Request>, AppError> {
    let store = state.db().conn()?;
    Ok(workspace::list_requests(&store, &workspace_id)?
        .into_iter()
        .map(with_request_revision)
        .collect())
}

/// Returns `(request_count, mock_server_count)` for `workspace_id` via indexed SQL `COUNT(*)`
/// queries without loading or deserializing request/mock JSON payloads.
pub fn workspace_item_counts_impl(
    state: &AppState,
    workspace_id: &str,
) -> Result<(usize, usize), AppError> {
    workspace::count_workspace_items(&*state.db().conn()?, workspace_id).map_err(AppError::from)
}
