//! Request persistence and placement validation within the workspace hierarchy. The row
//! mapping lives in `row`; the protocol and method codecs here are shared with the tree and
//! history modules.

mod row;

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};

use spanbay_base::proxy_url;
use spanbay_model::ai_request::RequestMode;
use spanbay_model::models::{
    CollectionId, FolderId, HttpMethod, NetworkOptions, ProtocolKind, Request, RequestId,
    WorkspaceId,
};

use crate::storage::{PlacementFault, StorageError, WorkspaceStore, secrets};
use row::{
    LIST_REQUESTS, LIST_REQUESTS_BY_COLLECTION, LIST_REQUESTS_BY_FOLDERS, SELECT_REQUEST_BY_ID,
    SELECT_REQUESTS_BY_IDS, StoredRequest, stored_request_from_row,
};
/// Longest request timeout a save keeps: the upper bound of the `network.timeout_ms` setting.
const MAX_REQUEST_TIMEOUT_MS: u64 = 3_600_000;

/// `options` as stored: a timeout of `0` (reqwest would fire it at once; Postman means "none")
/// becomes the default and one above [`MAX_REQUEST_TIMEOUT_MS`] is clamped (W-21).
fn stored_network_options(options: &NetworkOptions) -> NetworkOptions {
    let timeout_ms = match options.timeout_ms {
        0 => NetworkOptions::default().timeout_ms,
        ms => ms.min(MAX_REQUEST_TIMEOUT_MS),
    };
    NetworkOptions {
        timeout_ms,
        ..options.clone()
    }
}

/// Key of the saved examples inside `requests.network_options_json`: the examples ride in that
/// JSON object so the baseline schema needs no column for them.
pub(super) const EXAMPLES_KEY: &str = "examples";

/// The `network_options_json` text of `request`: its stored network options plus, when it has
/// any, its saved examples under [`EXAMPLES_KEY`].
fn network_options_json(request: &Request) -> Result<String, StorageError> {
    let mut value = serde_json::to_value(stored_network_options(&request.network_options))?;
    if !request.examples.is_empty()
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            EXAMPLES_KEY.to_owned(),
            serde_json::to_value(&request.examples)?,
        );
    }
    Ok(serde_json::to_string(&value)?)
}

impl WorkspaceStore {
    /// Upserts a request after validating its assertions and collection/folder placement.
    pub fn save_request(&self, request: &Request) -> Result<(), StorageError> {
        request.validate_assertions()?;
        request.validate_examples()?;
        request.validate_ai()?;
        self.validate_request_placement(request)?;
        self.upsert_request_row(request, true)
    }

    /// Upserts a request whose collection/folder placement was already verified in memory (such
    /// as during an atomic collection import).
    pub(super) fn save_request_imported(
        &self,
        request: &Request,
        may_have_proxy_secret: bool,
    ) -> Result<(), StorageError> {
        request.validate_assertions()?;
        request.validate_examples()?;
        request.validate_ai()?;
        self.upsert_request_row(request, may_have_proxy_secret)
    }

    pub(super) fn has_any_request_proxy_secret(&self) -> Result<bool, StorageError> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM secrets WHERE secret_ref LIKE 'request.%.proxy_password')",
            )?
            .query_row([], |row| row.get(0))?)
    }

    fn upsert_request_row(
        &self,
        request: &Request,
        may_have_proxy_secret: bool,
    ) -> Result<(), StorageError> {
        // Stored `ai_json` is `Some` exactly in AI API mode, whatever the caller passed.
        let ai_json = match (request.mode, &request.ai) {
            (RequestMode::AiApi, Some(ai)) => Some(serde_json::to_string(ai)?),
            _ => None,
        };

        let changed = self
            .connection
            .prepare_cached(
                "
                INSERT INTO requests (
                    id,
                    workspace_id,
                    collection_id,
                    folder_id,
                    name,
                    protocol,
                    method,
                    url,
                    query_params_json,
                    path_variables_json,
                    headers_json,
                    auth_json,
                    body_json,
                    network_options_json,
                    assertions_json,
                    description,
                    pre_request_script,
                    test_script,
                    position,
                    mode,
                    ai_json,
                    updated_at
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                ON CONFLICT(id) DO UPDATE SET
                    collection_id = excluded.collection_id,
                    folder_id = excluded.folder_id,
                    name = excluded.name,
                    protocol = excluded.protocol,
                    method = excluded.method,
                    url = excluded.url,
                    query_params_json = excluded.query_params_json,
                    path_variables_json = excluded.path_variables_json,
                    headers_json = excluded.headers_json,
                    auth_json = excluded.auth_json,
                    body_json = excluded.body_json,
                    network_options_json = excluded.network_options_json,
                    assertions_json = excluded.assertions_json,
                    description = excluded.description,
                    pre_request_script = excluded.pre_request_script,
                    test_script = excluded.test_script,
                    position = excluded.position,
                    mode = excluded.mode,
                    ai_json = excluded.ai_json,
                    updated_at = excluded.updated_at
                WHERE requests.workspace_id = excluded.workspace_id
                ",
            )?
            .execute(params![
                request.id.as_str(),
                request.workspace_id.as_str(),
                request.collection_id.as_ref().map(CollectionId::as_str),
                request.folder_id.as_ref().map(FolderId::as_str),
                request.name,
                protocol_to_storage(request.protocol),
                request.method.as_str(),
                request.url,
                serde_json::to_string(&request.query_params)?,
                serde_json::to_string(&request.path_variables)?,
                serde_json::to_string(&request.headers)?,
                serde_json::to_string(&request.auth)?,
                serde_json::to_string(&request.body)?,
                network_options_json(request)?,
                serde_json::to_string(&request.assertions)?,
                request.description,
                request.pre_request_script,
                request.test_script,
                request.position,
                request.mode.as_str(),
                ai_json,
            ])?;
        // An id owned by another workspace matches the conflict but not the WHERE guard.
        if changed == 0 {
            return Err(StorageError::ItemWorkspaceMismatch {
                kind: "request",
                id: request.id.as_str().to_owned(),
            });
        }
        // After the row: a failure here leaves a masked URL without its password, which the
        // caller sees as the error it is.
        self.store_request_proxy_password(request, may_have_proxy_secret)?;

        Ok(())
    }

    /// Keeps the request's proxy password in the secret store under `request.<id>.proxy_password`
    /// (the row holds only the masked URL): a URL with a new password stores it, one that carries
    /// the mask is untouched and keeps the stored password, anything else clears it when present.
    fn store_request_proxy_password(
        &self,
        request: &Request,
        may_have_proxy_secret: bool,
    ) -> Result<(), StorageError> {
        match request
            .network_options
            .proxy_url
            .as_deref()
            .map(proxy_url::split)
        {
            Some(proxy_url::Split {
                password: Some(password),
                ..
            }) => {
                let reference = proxy_url::request_secret(request.id.as_str());
                secrets::put(
                    &self.connection,
                    &reference,
                    &password,
                    spanbay_base::time::now_ms(),
                )?;
            }
            Some(proxy_url::Split {
                is_masked: true, ..
            }) => {}
            _ if may_have_proxy_secret => {
                let reference = proxy_url::request_secret(request.id.as_str());
                if secrets::get(&self.connection, &reference)?.is_some() {
                    secrets::delete(&self.connection, &reference)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Puts the stored proxy password back into a loaded request whose URL carries the mask.
    fn hydrate_request_proxy(&self, request: &mut Request) -> Result<(), StorageError> {
        let Some(url) = request.network_options.proxy_url.as_deref() else {
            return Ok(());
        };
        if !proxy_url::split(url).is_masked {
            return Ok(());
        }
        let reference = proxy_url::request_secret(request.id.as_str());
        if let Some(password) = secrets::get(&self.connection, &reference)? {
            request.network_options.proxy_url = Some(proxy_url::restore(url, &password));
        }
        Ok(())
    }

    fn validate_request_placement(&self, request: &Request) -> Result<(), StorageError> {
        if let Some(collection_id) = request.collection_id.as_ref() {
            let collection_workspace_id = self
                .connection
                .prepare_cached("SELECT workspace_id FROM collections WHERE id = ?1")?
                .query_row(params![collection_id.as_str()], |row| {
                    row.get::<_, String>(0)
                })
                .optional()?
                .ok_or_else(|| StorageError::InvalidRequestPlacement {
                    reason: format!("collection {} does not exist", collection_id.as_str()),
                    fault: PlacementFault::NotFound,
                })?;

            if collection_workspace_id != request.workspace_id.as_str() {
                return Err(StorageError::InvalidRequestPlacement {
                    reason: format!(
                        "collection {} belongs to workspace {collection_workspace_id}",
                        collection_id.as_str()
                    ),
                    fault: PlacementFault::Conflict,
                });
            }
        }

        let Some(folder_id) = request.folder_id.as_ref() else {
            return Ok(());
        };

        let (folder_collection_id, folder_workspace_id) = self
            .connection
            .prepare_cached(
                "
                SELECT folders.collection_id, collections.workspace_id
                FROM folders
                JOIN collections ON collections.id = folders.collection_id
                WHERE folders.id = ?1
                ",
            )?
            .query_row(params![folder_id.as_str()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?
            .ok_or_else(|| StorageError::InvalidRequestPlacement {
                reason: format!("folder {} does not exist", folder_id.as_str()),
                fault: PlacementFault::NotFound,
            })?;

        match request.collection_id.as_ref() {
            Some(collection_id) if folder_collection_id != collection_id.as_str() => {
                Err(StorageError::InvalidRequestPlacement {
                    reason: format!(
                        "folder {} belongs to collection {folder_collection_id}",
                        folder_id.as_str()
                    ),
                    fault: PlacementFault::Conflict,
                })
            }
            None if folder_workspace_id != request.workspace_id.as_str() => {
                Err(StorageError::InvalidRequestPlacement {
                    reason: format!(
                        "folder {} belongs to workspace {folder_workspace_id}",
                        folder_id.as_str()
                    ),
                    fault: PlacementFault::Conflict,
                })
            }
            _ => Ok(()),
        }
    }

    /// Finds the owner of a globally identified request for user-initiated navigation.
    pub fn request_workspace(&self, id: &RequestId) -> Result<Option<WorkspaceId>, StorageError> {
        let workspace = self
            .connection
            .prepare_cached("SELECT workspace_id FROM requests WHERE id = ?1")?
            .query_row(params![id.as_str()], |row| row.get::<_, String>(0))
            .optional()?;
        workspace
            .map(WorkspaceId::new)
            .transpose()
            .map_err(Into::into)
    }

    /// Loads one request of a workspace with its proxy password, or `None` when it does not
    /// exist there. Cached: every send and move reads a request.
    pub fn get_request(
        &self,
        workspace_id: &WorkspaceId,
        id: &RequestId,
    ) -> Result<Option<Request>, StorageError> {
        let row = self
            .connection
            .prepare_cached(SELECT_REQUEST_BY_ID)?
            .query_row(
                params![workspace_id.as_str(), id.as_str()],
                stored_request_from_row,
            )
            .optional()?;

        let mut request = row.map(StoredRequest::into_domain).transpose()?;
        if let Some(request) = request.as_mut() {
            self.hydrate_request_proxy(request)?;
        }
        Ok(request)
    }

    /// Puts the stored proxy passwords back into loaded requests whose URLs carry the mask.
    fn hydrate_requests_proxy(&self, requests: &mut [Request]) -> Result<(), StorageError> {
        let mut masked_indices = Vec::new();
        for (idx, req) in requests.iter().enumerate() {
            if req
                .network_options
                .proxy_url
                .as_deref()
                .is_some_and(|url| proxy_url::split(url).is_masked)
            {
                masked_indices.push(idx);
            }
        }
        if masked_indices.is_empty() {
            return Ok(());
        }
        if masked_indices.len() == 1 {
            return self.hydrate_request_proxy(&mut requests[masked_indices[0]]);
        }
        let refs: Vec<String> = masked_indices
            .iter()
            .map(|&idx| proxy_url::request_secret(requests[idx].id.as_str()))
            .collect();
        let refs_json = serde_json::to_string(&refs)?;
        let mut statement = self.connection.prepare_cached(
            "SELECT secret_ref, value_text FROM secrets WHERE secret_ref IN (SELECT value FROM json_each(?1))",
        )?;
        let rows = statement.query_map(params![refs_json], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut passwords = HashMap::with_capacity(masked_indices.len());
        for row in rows {
            let (secret_ref, pw) = row?;
            passwords.insert(secret_ref, pw);
        }
        for idx in masked_indices {
            let req = &mut requests[idx];
            let reference = proxy_url::request_secret(req.id.as_str());
            if let (Some(url), Some(pw)) = (
                req.network_options.proxy_url.as_deref(),
                passwords.get(&reference),
            ) {
                req.network_options.proxy_url = Some(proxy_url::restore(url, pw));
            }
        }
        Ok(())
    }

    /// Lists a workspace's requests ordered by position, creation time, and id.
    pub fn list_requests(&self, workspace_id: &str) -> Result<Vec<Request>, StorageError> {
        let mut statement = self.connection.prepare_cached(LIST_REQUESTS)?;
        let rows = statement.query_map(params![workspace_id], stored_request_from_row)?;

        let mut requests = Vec::new();
        for row in rows {
            requests.push(row?.into_domain()?);
        }
        self.hydrate_requests_proxy(&mut requests)?;

        Ok(requests)
    }

    /// Lists one collection's requests in a workspace, ordered by position, creation time, and id.
    pub fn list_requests_by_collection(
        &self,
        workspace_id: &str,
        collection_id: &CollectionId,
    ) -> Result<Vec<Request>, StorageError> {
        let mut statement = self
            .connection
            .prepare_cached(LIST_REQUESTS_BY_COLLECTION)?;
        let rows = statement.query_map(
            params![workspace_id, collection_id.as_str()],
            stored_request_from_row,
        )?;
        let mut requests = Vec::new();
        for row in rows {
            requests.push(row?.into_domain()?);
        }
        self.hydrate_requests_proxy(&mut requests)?;
        Ok(requests)
    }

    /// Lists the workspace requests that sit inside any of `folder_ids`, ordered by position,
    /// creation time, and id.
    pub fn list_requests_by_folders(
        &self,
        workspace_id: &str,
        folder_ids: &[FolderId],
    ) -> Result<Vec<Request>, StorageError> {
        if folder_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids_json = serde_json::to_string(folder_ids)?;
        let mut statement = self.connection.prepare_cached(LIST_REQUESTS_BY_FOLDERS)?;
        let rows = statement.query_map(params![workspace_id, ids_json], stored_request_from_row)?;
        let mut requests = Vec::new();
        for row in rows {
            requests.push(row?.into_domain()?);
        }
        self.hydrate_requests_proxy(&mut requests)?;
        Ok(requests)
    }

    /// Loads the workspace requests whose ids are in `ids`, ordered by position, creation time, and id.
    pub fn get_requests_by_ids(
        &self,
        workspace_id: &str,
        ids: &[String],
    ) -> Result<Vec<Request>, StorageError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids_json = serde_json::to_string(ids)?;
        let mut statement = self.connection.prepare_cached(SELECT_REQUESTS_BY_IDS)?;
        let rows = statement.query_map(params![workspace_id, ids_json], stored_request_from_row)?;
        let mut requests = Vec::new();
        for row in rows {
            requests.push(row?.into_domain()?);
        }
        self.hydrate_requests_proxy(&mut requests)?;
        Ok(requests)
    }

    /// Lists `(id, url)` pairs for all saved requests of `workspace_id` in list order, without
    /// reading or deserializing bodies, scripts, or examples.
    pub fn list_request_urls(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, url FROM requests WHERE workspace_id = ?1
             ORDER BY position ASC, created_at ASC, id ASC",
        )?;
        let rows = statement.query_map(params![workspace_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Moves a workspace's request to a collection/folder, appending after its siblings by
    /// default; `None` when the request does not exist in that workspace.
    pub fn move_request(
        &self,
        workspace_id: &WorkspaceId,
        id: &RequestId,
        target_collection_id: Option<&CollectionId>,
        target_folder_id: Option<&FolderId>,
        position: Option<i64>,
    ) -> Result<Option<Request>, StorageError> {
        let Some(mut request) = self.get_request(workspace_id, id)? else {
            return Ok(None);
        };

        request.collection_id = target_collection_id.cloned();
        request.folder_id = target_folder_id.cloned();
        self.validate_request_placement(&request)?;

        let position = match position {
            Some(position) => position,
            None => {
                let sibling_max = self
                    .connection
                    .prepare_cached(
                        "
                        SELECT COALESCE(MAX(position), 0)
                        FROM requests
                        WHERE workspace_id = ?1
                          AND collection_id IS ?2
                          AND folder_id IS ?3
                        ",
                    )?
                    .query_row(
                        params![
                            request.workspace_id.as_str(),
                            target_collection_id.map(CollectionId::as_str),
                            target_folder_id.map(FolderId::as_str),
                        ],
                        |row| row.get::<_, i64>(0),
                    )?;
                sibling_max.saturating_add(1)
            }
        };

        self.connection
            .prepare_cached(
                "
                UPDATE requests
                SET collection_id = ?2, folder_id = ?3, position = ?4,
                    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                WHERE workspace_id = ?5 AND id = ?1
                ",
            )?
            .execute(params![
                request.id.as_str(),
                target_collection_id.map(CollectionId::as_str),
                target_folder_id.map(FolderId::as_str),
                position,
                request.workspace_id.as_str(),
            ])?;

        self.get_request(&request.workspace_id, id)
    }

    /// Deletes a workspace's request by id. Returns whether a row was removed; its proxy
    /// password leaves the secret store with it.
    pub fn delete_request(
        &self,
        workspace_id: &WorkspaceId,
        id: &RequestId,
    ) -> Result<bool, StorageError> {
        let affected_rows = self
            .connection
            .prepare_cached("DELETE FROM requests WHERE workspace_id = ?1 AND id = ?2")?
            .execute(params![workspace_id.as_str(), id.as_str()])?;
        if affected_rows > 0 {
            secrets::delete(&self.connection, &proxy_url::request_secret(id.as_str()))?;
        }

        Ok(affected_rows > 0)
    }

    /// Stamps a saved request as created or edited by the agent at `now_ms`: it declares no host
    /// for secrets until the user sends it from the UI. Returns whether the request exists.
    pub fn mark_request_agent_touched(
        &self,
        workspace_id: &str,
        request_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "UPDATE requests SET agent_touched_ms = ?3 WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id, request_id, now_ms],
        )?;

        Ok(changed > 0)
    }

    /// Clears the agent marker of a request the user sent from the UI. Returns whether a marker
    /// was cleared.
    pub fn clear_request_agent_touched(
        &self,
        workspace_id: &str,
        request_id: &str,
    ) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "UPDATE requests SET agent_touched_ms = NULL
             WHERE workspace_id = ?1 AND id = ?2 AND agent_touched_ms IS NOT NULL",
            params![workspace_id, request_id],
        )?;

        Ok(changed > 0)
    }

    /// The ids of the workspace's saved requests the agent created or edited and the user has
    /// not sent from the UI since: the `untrusted_request_ids` of the declared-host rules.
    pub fn agent_touched_request_ids(
        &self,
        workspace_id: &str,
    ) -> Result<HashSet<String>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id FROM requests WHERE workspace_id = ?1 AND agent_touched_ms IS NOT NULL",
        )?;
        let ids = statement
            .query_map(params![workspace_id], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;

        Ok(ids)
    }
}

fn protocol_to_storage(protocol: ProtocolKind) -> &'static str {
    match protocol {
        ProtocolKind::HttpRest => "http_rest",
        ProtocolKind::Graphql => "graphql",
        ProtocolKind::WebSocket => "websocket",
        ProtocolKind::Grpc => "grpc",
    }
}

pub(super) fn protocol_from_storage(
    request_id: &str,
    protocol: &str,
) -> Result<ProtocolKind, StorageError> {
    match protocol {
        "http_rest" => Ok(ProtocolKind::HttpRest),
        "graphql" => Ok(ProtocolKind::Graphql),
        "websocket" => Ok(ProtocolKind::WebSocket),
        "grpc" => Ok(ProtocolKind::Grpc),
        _ => Err(StorageError::InvalidProtocol {
            request_id: request_id.to_owned(),
            protocol: protocol.to_owned(),
        }),
    }
}

pub(super) fn http_method_from_storage(
    request_id: &str,
    method: &str,
) -> Result<HttpMethod, StorageError> {
    match method {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "HEAD" => Ok(HttpMethod::Head),
        "OPTIONS" => Ok(HttpMethod::Options),
        _ => Err(StorageError::InvalidHttpMethod {
            request_id: request_id.to_owned(),
            method: method.to_owned(),
        }),
    }
}
