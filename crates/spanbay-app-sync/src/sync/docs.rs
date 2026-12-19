//! The documents of a sync directory: typed bodies, identity and the collection of local data.
//!
//! A [`Doc`] is one file's worth of one entity. Local data and incoming files both become `Doc`s
//! through [`Doc::from_value`], so a comparison never depends on which side a body came from.

use std::collections::{BTreeMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use spanbay_base::error::AppError;
use spanbay_llm::llm::catalog;
use spanbay_llm::llm::{
    providers::{KeyStrategy, Provider},
    records::ProviderModel,
    store,
};
use spanbay_model::agent::{AgentMcpServer, McpTransportConfig};
use spanbay_model::model_catalog::{
    MAX_ID_CHARS, ModelAlias, ModelPricing, ProviderPricing, UNLISTED_PREFIX, UserModelInput,
};
use spanbay_model::settings::policy::local_only_fields;
use spanbay_model::settings::{Settings, SettingsSection, remove_path};
use spanbay_model::{
    Collection, Environment, EnvironmentVariable, Flow, Folder, GlobalProfile, MockServer, Request,
    Workspace,
};
use spanbay_store::{agent, workspace};

use super::SyncKind;

/// One skill reference: the name, where it was found and its enabled flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SkillRef {
    pub(crate) name: String,
    pub(crate) origin: String,
    pub(crate) enabled: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct AppGlobalsBody {
    pub(super) variables: Vec<EnvironmentVariable>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct GlobalProfileBody {
    pub(super) profile: GlobalProfile,
}

#[derive(Serialize, Deserialize)]
pub(super) struct WorkspaceBody {
    pub(super) workspace: Workspace,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CollectionBody {
    pub(super) collection: Collection,
    pub(super) folders: Vec<Folder>,
    pub(super) requests: Vec<Request>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct LooseBody {
    pub(super) workspace_id: String,
    pub(super) requests: Vec<Request>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct EnvironmentBody {
    pub(super) environment: Environment,
}

#[derive(Serialize, Deserialize)]
pub(super) struct GlobalsBody {
    pub(super) workspace_id: String,
    pub(super) variables: Vec<EnvironmentVariable>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct MockBody {
    pub(super) mock_server: MockServer,
}

#[derive(Serialize, Deserialize)]
pub(super) struct FlowBody {
    pub(super) flow: Flow,
}

/// A provider key as a sync file carries it: the secret travels (masked unless the export
/// includes secrets) because the file, not the secret store, is the transport.
#[derive(Serialize, Deserialize)]
pub(super) struct SyncKey {
    pub(super) id: String,
    pub(super) provider_id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) secret: String,
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) position: i64,
    #[serde(default)]
    pub(super) created_at_ms: i64,
    #[serde(default)]
    pub(super) updated_at_ms: i64,
    /// Absent when empty, so files written before key notes existed compare unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) notes: String,
    /// The relay group the key belongs to (format 2); absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_name: Option<String>,
    /// The protocols the key is limited to (format 2); absent when not limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) protocols: Option<Vec<spanbay_llm::llm::wire::Protocol>>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct ProviderBody {
    pub(super) provider: Provider,
    pub(super) keys: Vec<SyncKey>,
    pub(super) models: Vec<ProviderModel>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CustomModelsBody {
    #[serde(default)]
    pub(super) models: Vec<UserModelInput>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct PricingBody {
    #[serde(default)]
    pub(super) model_pricing: Vec<ModelPricing>,
    #[serde(default)]
    pub(super) provider_pricing: Vec<ProviderPricing>,
    #[serde(default)]
    pub(super) model_aliases: Vec<ModelAlias>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct McpBody {
    pub(super) server: AgentMcpServer,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SkillsBody {
    pub(super) skills: Vec<SkillRef>,
}

/// One entity as a sync document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Doc {
    pub(crate) kind: SyncKind,
    /// Identity within the kind.
    pub(crate) key: String,
    pub(crate) name: String,
    /// The owning workspace of workspace-scoped kinds.
    pub(crate) workspace: Option<String>,
    /// Last change, when the entity records one in its file.
    pub(crate) updated_at_ms: Option<i64>,
    /// Row time of a local entity whose file carries no `updated_at_ms` (workspaces, loose
    /// requests, settings sections); `None` when the store keeps none, which counts as 0.
    pub(crate) row_ms: Option<i64>,
    /// The relative path of the file an incoming document was read from (`None` for local data).
    pub(crate) file: Option<String>,
    /// Content fingerprint of the file an incoming document was read from (`None` for local data).
    pub(crate) fingerprint: Option<String>,
    /// The file content without the top-level `updated_at_ms`.
    pub(crate) body: Value,
}

fn typed<T: Serialize + DeserializeOwned>(raw: Value) -> Result<(T, Value), String> {
    let parsed: T = serde_json::from_value(raw).map_err(|error| error.to_string())?;
    let body = serde_json::to_value(&parsed).map_err(|error| error.to_string())?;
    Ok((parsed, body))
}

/// Writes `proxy_url` into the nested `section` object of a document body.
fn set_nested_proxy_url(
    body: &mut Value,
    section: &str,
    proxy_url: String,
    remove_when_empty: bool,
) {
    if let Some(Value::Object(obj)) = body.get_mut(section) {
        if remove_when_empty && proxy_url.is_empty() {
            obj.remove("proxy_url");
        } else {
            obj.insert("proxy_url".to_owned(), Value::String(proxy_url));
        }
    }
}

/// Extracts `requests[i].network_options.proxy_url` from a raw JSON document before `typed`
/// re-serializes `NetworkOptions` (which would mask `{{secret:...}}` placeholders or passwords).
fn raw_requests_proxy_urls(raw: &Value) -> Vec<Option<String>> {
    raw.get("requests")
        .and_then(Value::as_array)
        .map(|requests| {
            requests
                .iter()
                .map(|request| {
                    request
                        .pointer("/network_options/proxy_url")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Writes unmasked `proxy_url` values back into `body["requests"][i]["network_options"]`.
fn restore_requests_proxy_urls(body: &mut Value, proxy_urls: Vec<Option<String>>) {
    if let Some(Value::Array(requests)) = body.get_mut("requests") {
        for (request, proxy_url) in requests.iter_mut().zip(proxy_urls) {
            if let Some(Value::Object(net)) = request.get_mut("network_options") {
                net.insert(
                    "proxy_url".to_owned(),
                    proxy_url.map_or(Value::Null, Value::String),
                );
            }
        }
    }
}

fn validate_custom_models_doc(raw: Value) -> Result<Value, String> {
    let parsed: CustomModelsBody =
        serde_json::from_value(raw).map_err(|error| error.to_string())?;
    let mut models = Vec::with_capacity(parsed.models.len());
    let mut seen = HashSet::with_capacity(parsed.models.len());
    for item in parsed.models {
        let valid = item
            .validated()
            .map_err(|error| error.message().to_owned())?;
        if valid.family.chars().any(char::is_control)
            || valid.model_id.chars().any(char::is_control)
            || valid.name.chars().any(char::is_control)
        {
            return Err("custom model fields must not contain control characters".to_owned());
        }
        if !seen.insert((valid.family.clone(), valid.model_id.clone())) {
            return Err(format!(
                "duplicate custom model {}/{}",
                valid.family, valid.model_id
            ));
        }
        models.push(valid);
    }
    models.sort_by(|a, b| (&a.family, &a.model_id).cmp(&(&b.family, &b.model_id)));
    serde_json::to_value(&CustomModelsBody { models }).map_err(|error| error.to_string())
}

fn validate_pricing_doc(raw: Value) -> Result<Value, String> {
    let check_id = |label: &str, value: &str| -> Result<String, String> {
        let trimmed = value.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > MAX_ID_CHARS
            || trimmed.chars().any(char::is_control)
        {
            return Err(format!(
                "{label} must be 1 to {MAX_ID_CHARS} printable characters"
            ));
        }
        Ok(trimmed.to_owned())
    };
    let parsed: PricingBody = serde_json::from_value(raw).map_err(|error| error.to_string())?;

    let mut model_pricing = Vec::with_capacity(parsed.model_pricing.len());
    let mut seen_pricing = HashSet::with_capacity(parsed.model_pricing.len());
    for item in parsed.model_pricing {
        let mut valid = item
            .validated()
            .map_err(|error| error.message().to_owned())?;
        if valid.provider_id.chars().count() > MAX_ID_CHARS
            || valid.provider_id.chars().any(char::is_control)
            || valid.model_id.chars().any(char::is_control)
        {
            return Err("pricing row ids must be valid printable identifiers".to_owned());
        }
        if let Some(family) = valid.catalog_family.as_deref() {
            valid.catalog_family = Some(check_id("catalog family", family)?);
        }
        if !seen_pricing.insert((valid.provider_id.clone(), valid.model_id.clone())) {
            return Err(format!(
                "duplicate model pricing row ({}, {})",
                valid.provider_id, valid.model_id
            ));
        }
        model_pricing.push(valid);
    }
    model_pricing.sort_by(|a, b| (&a.provider_id, &a.model_id).cmp(&(&b.provider_id, &b.model_id)));

    let mut provider_pricing = Vec::with_capacity(parsed.provider_pricing.len());
    let mut seen_bases = HashSet::with_capacity(parsed.provider_pricing.len());
    for item in parsed.provider_pricing {
        let provider_id = check_id("provider id", &item.provider_id)?;
        let catalog_family = check_id("catalog family", &item.catalog_family)?;
        if !seen_bases.insert(provider_id.clone()) {
            return Err(format!(
                "duplicate provider pricing basis for {provider_id}"
            ));
        }
        provider_pricing.push(ProviderPricing {
            provider_id,
            catalog_family,
            updated_at_ms: item.updated_at_ms,
        });
    }
    provider_pricing.sort_by(|a, b| a.provider_id.cmp(&b.provider_id));

    let mut model_aliases = Vec::with_capacity(parsed.model_aliases.len());
    let mut seen_aliases = HashSet::with_capacity(parsed.model_aliases.len());
    for item in parsed.model_aliases {
        let provider_id = check_id("provider id", &item.provider_id)?;
        let model_id = check_id("model id", &item.model_id)?;
        let model_key = check_id("model key", &item.model_key)?;
        if model_key.starts_with(UNLISTED_PREFIX) {
            return Err(format!(
                "alias target {model_key} must be a catalog model key"
            ));
        }
        if !seen_aliases.insert((provider_id.clone(), model_id.clone())) {
            return Err(format!("duplicate model alias ({provider_id}, {model_id})"));
        }
        model_aliases.push(ModelAlias {
            provider_id,
            model_id,
            model_key,
            updated_at_ms: item.updated_at_ms,
        });
    }
    model_aliases.sort_by(|a, b| (&a.provider_id, &a.model_id).cmp(&(&b.provider_id, &b.model_id)));

    serde_json::to_value(&PricingBody {
        model_pricing,
        provider_pricing,
        model_aliases,
    })
    .map_err(|error| error.to_string())
}

impl Doc {
    /// Validates `raw` as a `kind` document (the top-level `updated_at_ms` is lifted out) and
    /// derives its identity. Settings documents are built by [`Doc::settings`] instead.
    pub(crate) fn from_value(kind: SyncKind, raw: Value) -> Result<Self, String> {
        let updated_at_ms = raw.get("updated_at_ms").and_then(Value::as_i64);
        let doc = |key: &str, name: &str, workspace: Option<&str>, body| Self {
            kind,
            key: key.to_owned(),
            name: name.to_owned(),
            workspace: workspace.map(str::to_owned),
            updated_at_ms,
            row_ms: None,
            file: None,
            fingerprint: None,
            body,
        };
        let blank = |what: &str, value: &str| {
            if value.trim().is_empty() {
                Err(format!("{what} must not be blank"))
            } else {
                Ok(())
            }
        };
        Ok(match kind {
            SyncKind::AppGlobals => {
                let (_, body) = typed::<AppGlobalsBody>(raw)?;
                doc("app_globals", "global variables", None, body)
            }
            SyncKind::GlobalProfile => {
                let proxy_url = raw.pointer("/profile/proxy_url").cloned();
                let (parsed, mut body) = typed::<GlobalProfileBody>(raw)?;
                blank("global profile name", &parsed.profile.name)?;
                if let Some(Value::String(proxy_url)) = proxy_url {
                    set_nested_proxy_url(&mut body, "profile", proxy_url, false);
                }
                if let Some(Value::Object(profile)) = body.get_mut("profile") {
                    profile.remove("is_active");
                }
                doc(parsed.profile.id.as_str(), &parsed.profile.name, None, body)
            }
            SyncKind::Workspace => {
                let (parsed, body) = typed::<WorkspaceBody>(raw)?;
                let workspace = parsed.workspace;
                blank("workspace name", &workspace.name)?;
                doc(workspace.id.as_str(), &workspace.name, None, body)
            }
            SyncKind::Collection => {
                let proxy_urls = raw_requests_proxy_urls(&raw);
                let (parsed, mut body) = typed::<CollectionBody>(raw)?;
                let collection = parsed.collection;
                blank("collection name", &collection.name)?;
                restore_requests_proxy_urls(&mut body, proxy_urls);
                doc(
                    collection.id.as_str(),
                    &collection.name,
                    Some(collection.workspace_id.as_str()),
                    body,
                )
            }
            SyncKind::LooseRequests => {
                let proxy_urls = raw_requests_proxy_urls(&raw);
                let (parsed, mut body) = typed::<LooseBody>(raw)?;
                restore_requests_proxy_urls(&mut body, proxy_urls);
                doc(
                    &parsed.workspace_id,
                    "requests without a collection",
                    Some(&parsed.workspace_id),
                    body,
                )
            }
            SyncKind::Environment => {
                let proxy_url = raw.pointer("/environment/proxy_url").cloned();
                let (parsed, mut body) = typed::<EnvironmentBody>(raw)?;
                let environment = parsed.environment;
                blank("environment name", &environment.name)?;
                if let Some(Value::String(proxy_url)) = proxy_url {
                    set_nested_proxy_url(&mut body, "environment", proxy_url, true);
                }
                doc(
                    environment.id.as_str(),
                    &environment.name,
                    Some(environment.workspace_id.as_str()),
                    body,
                )
            }
            SyncKind::Globals => {
                let (parsed, body) = typed::<GlobalsBody>(raw)?;
                doc(
                    &parsed.workspace_id,
                    "globals",
                    Some(&parsed.workspace_id),
                    body,
                )
            }
            SyncKind::Mock => {
                let (parsed, body) = typed::<MockBody>(raw)?;
                let server = parsed.mock_server;
                doc(
                    &server.id,
                    &server.name,
                    Some(server.workspace_id.as_str()),
                    body,
                )
            }
            SyncKind::Flow => {
                let (parsed, body) = typed::<FlowBody>(raw)?;
                let flow = parsed.flow;
                doc(&flow.id, &flow.name, Some(flow.workspace_id.as_str()), body)
            }
            SyncKind::LlmProvider => {
                let proxy_url = raw.pointer("/provider/proxy_url").cloned();
                let (parsed, mut body) = typed::<ProviderBody>(raw)?;
                blank("provider id", &parsed.provider.id)?;
                // Parsing and writing back would read a `{{secret:..}}` placeholder as a masked
                // password: keep the text as the file wrote it.
                if let Some(Value::String(proxy_url)) = proxy_url {
                    set_nested_proxy_url(&mut body, "provider", proxy_url, false);
                }
                doc(&parsed.provider.id, &parsed.provider.name, None, body)
            }
            SyncKind::LlmCustomModels => doc(
                "custom_models",
                "custom models",
                None,
                validate_custom_models_doc(raw)?,
            ),
            SyncKind::LlmPricing => {
                doc("pricing", "model pricing", None, validate_pricing_doc(raw)?)
            }
            SyncKind::McpServer => {
                let (parsed, mut body) = typed::<McpBody>(raw)?;
                blank("MCP server name", &parsed.server.name)?;
                // `trusted` is a local decision: never exported, never imported.
                if let Some(Value::Object(server)) = body.get_mut("server") {
                    server.remove("trusted");
                }
                doc(&parsed.server.name, &parsed.server.name, None, body)
            }
            SyncKind::Skills => {
                let (_, body) = typed::<SkillsBody>(raw)?;
                doc("skills", "skills", None, body)
            }
            SyncKind::Settings => return Err("settings sections are built per section".to_owned()),
        })
    }

    /// A document built from local data.
    fn local<T: Serialize>(
        kind: SyncKind,
        key: &str,
        name: &str,
        workspace: Option<&str>,
        body: &T,
        updated_at_ms: Option<i64>,
    ) -> Result<Self, AppError> {
        let mut body =
            serde_json::to_value(body).map_err(|error| AppError::internal(error.to_string()))?;
        if let Value::Object(fields) = &mut body {
            fields.remove("updated_at_ms");
        }
        Ok(Self {
            kind,
            key: key.to_owned(),
            name: name.to_owned(),
            workspace: workspace.map(str::to_owned),
            updated_at_ms,
            row_ms: None,
            file: None,
            fingerprint: None,
            body,
        })
    }

    /// [`Doc::local`] for an entity whose file records no timestamp: `row_ms` is the store's row
    /// time, used only when comparing with an incoming copy.
    fn local_with_row_time<T: Serialize>(
        kind: SyncKind,
        key: &str,
        name: &str,
        workspace: Option<&str>,
        body: &T,
        row_ms: Option<i64>,
    ) -> Result<Self, AppError> {
        let mut doc = Self::local(kind, key, name, workspace, body, None)?;
        doc.row_ms = row_ms;
        Ok(doc)
    }

    /// One settings section as a document; `row_ms` is the time of its stored row, if any.
    pub(crate) fn settings(section: SettingsSection, value: Value, row_ms: Option<i64>) -> Self {
        Self {
            kind: SyncKind::Settings,
            key: section.as_str().to_owned(),
            name: section.as_str().to_owned(),
            workspace: None,
            updated_at_ms: None,
            row_ms,
            file: None,
            fingerprint: None,
            body: value,
        }
    }

    /// The time the merge rule compares: the recorded one, else the row time; 0 when unknown.
    pub(crate) fn merge_time_ms(&self) -> i64 {
        self.updated_at_ms.or(self.row_ms).unwrap_or(0)
    }
}

/// Orders children by position, then id, so documents do not depend on row creation order.
fn by_position<T>(items: &mut [T], key: impl Fn(&T) -> (i64, String)) {
    items.sort_by_key(key);
}

/// Everything configurable on this machine as documents, in a deterministic order.
pub(crate) fn collect_local(
    store: &spanbay_store::DbConnection,
    settings: &Settings,
    skills: &[(String, String)],
) -> Result<Vec<Doc>, AppError> {
    let storage = AppError::from;
    let connection = store;
    let mut docs = Vec::new();

    let app_globals: Vec<EnvironmentVariable> = workspace::list_app_global_variables(store)
        .map_err(storage)?
        .iter()
        .map(EnvironmentVariable::without_local_override)
        .collect();
    if !app_globals.is_empty() {
        docs.push(Doc::local(
            SyncKind::AppGlobals,
            "app_globals",
            "global variables",
            None,
            &AppGlobalsBody {
                variables: app_globals,
            },
            None,
        )?);
    }
    let profile_stamps = workspace::sync_global_profile_stamps(store).map_err(storage)?;
    for mut profile in workspace::list_global_profiles(store).map_err(storage)? {
        let updated = profile_stamps.get(profile.id.as_str()).copied();
        let proxy_url = profile.proxy_url.clone();
        let id = profile.id.as_str().to_owned();
        let name = profile.name.clone();
        profile = profile.without_local_overrides();
        profile.is_active = false;
        let mut doc = Doc::local(
            SyncKind::GlobalProfile,
            &id,
            &name,
            None,
            &GlobalProfileBody { profile },
            updated,
        )?;
        if let Some(Value::Object(profile_obj)) = doc.body.get_mut("profile") {
            profile_obj.remove("is_active");
        }
        if !proxy_url.is_empty() {
            set_nested_proxy_url(&mut doc.body, "profile", proxy_url, false);
        }
        docs.push(doc);
    }

    for workspace in workspace::list_workspaces(store).map_err(storage)? {
        let wid = workspace.id.as_str();
        let stamps = workspace::sync_workspace_stamps(store, wid).map_err(storage)?;
        docs.push(Doc::local_with_row_time(
            SyncKind::Workspace,
            wid,
            &workspace.name,
            None,
            &WorkspaceBody {
                workspace: workspace.clone(),
            },
            stamps.workspaces.get(wid).copied(),
        )?);

        let mut requests_by_collection: BTreeMap<Option<String>, Vec<Request>> = BTreeMap::new();
        for mut request in workspace::list_requests(store, wid).map_err(storage)? {
            // The agent-touched marker is this machine's trust decision: never exported.
            request.agent_touched_ms = None;
            let key = request
                .collection_id
                .as_ref()
                .map(|id| id.as_str().to_owned());
            requests_by_collection.entry(key).or_default().push(request);
        }
        let mut folders_by_collection: BTreeMap<String, Vec<Folder>> = BTreeMap::new();
        for folder in workspace::list_workspace_folders(store, &workspace.id).map_err(storage)? {
            folders_by_collection
                .entry(folder.collection_id.as_str().to_owned())
                .or_default()
                .push(folder);
        }
        for collection in workspace::list_collections(store, wid).map_err(storage)? {
            let mut folders = folders_by_collection
                .remove(collection.id.as_str())
                .unwrap_or_default();
            by_position(&mut folders, |folder| {
                (folder.position, folder.id.as_str().to_owned())
            });
            let mut members = requests_by_collection
                .remove(&Some(collection.id.as_str().to_owned()))
                .unwrap_or_default();
            by_position(&mut members, |request| {
                (request.position, request.id.as_str().to_owned())
            });
            let proxy_urls: Vec<Option<String>> = members
                .iter()
                .map(|request| request.network_options.proxy_url.clone())
                .collect();
            let id = collection.id.as_str().to_owned();
            let name = collection.name.clone();
            let updated = [
                &stamps.collections,
                &stamps.folders,
                &stamps.collection_requests,
            ]
            .into_iter()
            .filter_map(|map| map.get(id.as_str()).copied())
            .max();
            let mut doc = Doc::local(
                SyncKind::Collection,
                &id,
                &name,
                Some(wid),
                &CollectionBody {
                    collection,
                    folders,
                    requests: members,
                },
                updated,
            )?;
            restore_requests_proxy_urls(&mut doc.body, proxy_urls);
            docs.push(doc);
        }

        let mut loose = requests_by_collection.remove(&None).unwrap_or_default();
        if !loose.is_empty() {
            by_position(&mut loose, |request| {
                (request.position, request.id.as_str().to_owned())
            });
            let proxy_urls: Vec<Option<String>> = loose
                .iter()
                .map(|request| request.network_options.proxy_url.clone())
                .collect();
            let mut doc = Doc::local_with_row_time(
                SyncKind::LooseRequests,
                wid,
                "requests without a collection",
                Some(wid),
                &LooseBody {
                    workspace_id: wid.to_owned(),
                    requests: loose,
                },
                stamps.loose_requests.get(wid).copied(),
            )?;
            restore_requests_proxy_urls(&mut doc.body, proxy_urls);
            docs.push(doc);
        }

        for environment in workspace::list_environments(store, wid).map_err(storage)? {
            let updated = stamps.environments.get(environment.id.as_str()).copied();
            let proxy_url = environment.proxy_url.clone();
            let id = environment.id.as_str().to_owned();
            let name = environment.name.clone();
            let environment = environment.without_local_overrides();
            let mut doc = Doc::local(
                SyncKind::Environment,
                &id,
                &name,
                Some(wid),
                &EnvironmentBody { environment },
                updated,
            )?;
            if !proxy_url.is_empty() {
                set_nested_proxy_url(&mut doc.body, "environment", proxy_url, true);
            }
            docs.push(doc);
        }
        let variables: Vec<EnvironmentVariable> = workspace::list_global_variables(store, wid)
            .map_err(storage)?
            .iter()
            .map(EnvironmentVariable::without_local_override)
            .collect();
        if !variables.is_empty() {
            docs.push(Doc::local(
                SyncKind::Globals,
                wid,
                "globals",
                Some(wid),
                &GlobalsBody {
                    workspace_id: wid.to_owned(),
                    variables,
                },
                None,
            )?);
        }
        for server in workspace::list_mock_servers(store, wid).map_err(storage)? {
            let updated = Some(server.updated_at_ms);
            let id = server.id.clone();
            let name = server.name.clone();
            docs.push(Doc::local(
                SyncKind::Mock,
                &id,
                &name,
                Some(wid),
                &MockBody {
                    mock_server: server,
                },
                updated,
            )?);
        }
        for flow in workspace::list_flows(store, wid).map_err(storage)? {
            let updated = Some(flow.updated_at_ms);
            let id = flow.id.clone();
            let name = flow.name.clone();
            docs.push(Doc::local(
                SyncKind::Flow,
                &id,
                &name,
                Some(wid),
                &FlowBody { flow },
                updated,
            )?);
        }
    }

    let mut keys = store::list_resolved_keys(connection)?
        .into_iter()
        .map(|resolved| {
            let secret = match resolved.key.global_secret_ref.as_deref() {
                Some(global_key) => format!("{{{{global.{global_key}}}}}"),
                None => resolved.secret,
            };
            SyncKey {
                id: resolved.key.id,
                provider_id: resolved.key.provider_id,
                name: resolved.key.name,
                secret,
                enabled: resolved.key.enabled,
                position: resolved.key.position,
                created_at_ms: resolved.key.created_at_ms,
                updated_at_ms: resolved.key.updated_at_ms,
                notes: resolved.key.notes.unwrap_or_default(),
                group_name: resolved.key.group_name.filter(|name| !name.is_empty()),
                protocols: resolved.key.protocols.filter(|list| !list.is_empty()),
            }
        })
        .fold(
            BTreeMap::<String, Vec<SyncKey>>::new(),
            |mut grouped, key| {
                grouped
                    .entry(key.provider_id.clone())
                    .or_default()
                    .push(key);
                grouped
            },
        );
    let mut models = store::list_models(connection, None)?.into_iter().fold(
        BTreeMap::<String, Vec<ProviderModel>>::new(),
        |mut grouped, model| {
            grouped
                .entry(model.provider_id.clone())
                .or_default()
                .push(model);
            grouped
        },
    );
    for mut provider in store::list_providers(connection)? {
        // Rotation settings at their defaults are left out (an absent field means the default on
        // import), so files written before they existed compare unchanged.
        provider.key_strategy = provider.key_strategy.filter(|s| *s != KeyStrategy::Primary);
        provider.key_cooldown = provider.key_cooldown.filter(|on| !on);
        // The review mark is this machine's: the importing side sets its own (C-S1).
        provider.review_pending_since_ms = None;
        let own_keys = keys.remove(&provider.id).unwrap_or_default();
        let own_models = models.remove(&provider.id).unwrap_or_default();
        let updated = own_keys
            .iter()
            .map(|key| key.updated_at_ms)
            .chain([provider.updated_at_ms])
            .max();
        // `Provider` serializes its proxy URL masked; the document carries the real one so the
        // slot table can mask it on export (and Include secrets can carry the password).
        let proxy_url = provider.proxy_url.clone();
        let id = provider.id.clone();
        let name = provider.name.clone();
        let mut doc = Doc::local(
            SyncKind::LlmProvider,
            &id,
            &name,
            None,
            &ProviderBody {
                provider,
                keys: own_keys,
                models: own_models,
            },
            updated,
        )?;
        set_nested_proxy_url(&mut doc.body, "provider", proxy_url, false);
        docs.push(doc);
    }
    let user_models = catalog::list_user_models(connection)?;
    if !user_models.is_empty() {
        let updated = user_models
            .iter()
            .map(|(_, ts)| *ts)
            .filter(|&ts| ts > 0)
            .max();
        let models: Vec<UserModelInput> = user_models.into_iter().map(|(m, _)| m).collect();
        docs.push(Doc::local(
            SyncKind::LlmCustomModels,
            "custom_models",
            "custom models",
            None,
            &CustomModelsBody { models },
            updated,
        )?);
    }
    let model_pricing = store::list_pricing(connection, None)?;
    let provider_pricing = store::list_provider_pricing(connection)?;
    let model_aliases = store::list_aliases(connection)?;
    if !model_pricing.is_empty() || !provider_pricing.is_empty() || !model_aliases.is_empty() {
        let updated = model_pricing
            .iter()
            .map(|row| row.updated_at_ms)
            .chain(provider_pricing.iter().map(|row| row.updated_at_ms))
            .chain(model_aliases.iter().map(|row| row.updated_at_ms))
            .filter(|&ts| ts > 0)
            .max();
        docs.push(Doc::local(
            SyncKind::LlmPricing,
            "pricing",
            "model pricing",
            None,
            &PricingBody {
                model_pricing,
                provider_pricing,
                model_aliases,
            },
            updated,
        )?);
    }
    for mut server in agent::list_agent_mcp_servers(store).map_err(storage)? {
        unmask_mcp_transport(store, &server.id, &mut server.transport);
        let updated = Some(server.updated_at_ms);
        let name = server.name.clone();
        let mut doc = Doc::local(
            SyncKind::McpServer,
            &name,
            &name,
            None,
            &McpBody { server },
            updated,
        )?;
        if let Some(Value::Object(server_obj)) = doc.body.get_mut("server") {
            server_obj.remove("trusted");
        }
        docs.push(doc);
    }

    let flags = agent::list_agent_skill_flags(store).map_err(storage)?;
    let mut refs: Vec<SkillRef> = skills
        .iter()
        .map(|(name, origin)| SkillRef {
            name: name.clone(),
            origin: origin.clone(),
            enabled: flags.get(name).copied().unwrap_or(true),
        })
        .collect();
    refs.sort_by(|a, b| a.name.cmp(&b.name));
    docs.push(Doc::local(
        SyncKind::Skills,
        "skills",
        "skills",
        None,
        &SkillsBody { skills: refs },
        None,
    )?);

    let section_times = workspace::sync_section_times(store).map_err(storage)?;
    for section in SettingsSection::ALL
        .iter()
        .copied()
        .filter(|section| *section != SettingsSection::Sync)
    {
        let mut value = settings.section_value(section);
        // Local-only settings and the hints of local secrets stay on this machine.
        for path in local_only_fields(section) {
            remove_path(&mut value, path);
        }
        if section == SettingsSection::Ai {
            // The search keys travel with the `search` group (as values only under "Include
            // secrets", else as placeholders); they are stored apart from the settings.
            for (field, secret_ref) in [
                ("tavily_key", spanbay_base::secrets::SEARCH_TAVILY),
                ("brave_key", spanbay_base::secrets::SEARCH_BRAVE),
            ] {
                let key = spanbay_store::secrets::get(store, secret_ref)
                    .map_err(storage)?
                    .unwrap_or_default();
                if let Some(Value::Object(search)) = value.get_mut("search") {
                    search.insert(field.to_owned(), Value::String(key));
                }
            }
        }
        docs.push(Doc::settings(
            section,
            value,
            section_times.get(section.as_str()).copied(),
        ));
    }

    docs.sort_by(|a, b| (a.kind, &a.key).cmp(&(b.kind, &b.key)));
    Ok(docs)
}

/// The settings section named `name`, if it is one that syncs.
pub(super) fn syncable_section(name: &str) -> Option<SettingsSection> {
    SettingsSection::ALL
        .iter()
        .copied()
        .find(|section| section.as_str() == name && *section != SettingsSection::Sync)
}

/// Section values of the settings documents by name (for `settings.json`).
pub(super) fn settings_map(docs: &[Doc]) -> BTreeMap<String, Value> {
    docs.iter()
        .filter(|doc| doc.kind == SyncKind::Settings)
        .map(|doc| (doc.key.clone(), doc.body.clone()))
        .collect()
}

/// Replaces the `{{secret:mcp.…}}` placeholders the store keeps in an MCP server's transport with
/// the stored values, so the export's own masking (by slot, unless `include_secrets`) sees the real
/// values exactly as it did before secrets left the table. A placeholder without a stored value
/// stays as it is (it exports as the same placeholder and imports empty with a warning).
pub(super) fn unmask_mcp_transport(
    store: &spanbay_store::DbConnection,
    server_id: &str,
    transport: &mut McpTransportConfig,
) {
    const OPEN: &str = "{{secret:";
    let prefix = format!("mcp.{server_id}.");
    let collect_keys = |text: &str, keys: &mut Vec<String>| {
        if server_id.is_empty() {
            return;
        }
        let mut rest = text;
        while let Some(start) = rest.find(OPEN) {
            let after = &rest[start + OPEN.len()..];
            let Some(end) = after.find("}}") else {
                break;
            };
            let key = &after[..end];
            if key.starts_with(&prefix) && !keys.iter().any(|existing| existing == key) {
                keys.push(key.to_owned());
            }
            rest = &after[end + 2..];
        }
    };
    let mut keys = Vec::new();
    match &*transport {
        McpTransportConfig::Stdio { args, env, .. } => {
            args.iter().for_each(|arg| collect_keys(arg, &mut keys));
            env.values().for_each(|val| collect_keys(val, &mut keys));
        }
        McpTransportConfig::Http { url, headers } | McpTransportConfig::Sse { url, headers } => {
            collect_keys(url, &mut keys);
            headers
                .values()
                .for_each(|val| collect_keys(val, &mut keys));
        }
    }
    let resolved = spanbay_store::secrets::get_many(store, &keys).unwrap_or_default();
    let unmask = |text: &str| -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find(OPEN) {
            out.push_str(&rest[..start]);
            let after = &rest[start + OPEN.len()..];
            let Some(end) = after.find("}}") else {
                rest = &rest[start..];
                break;
            };
            let key = &after[..end];
            match resolved.get(key) {
                Some(value) => out.push_str(value),
                None => out.push_str(&rest[start..start + OPEN.len() + end + 2]),
            }
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        out
    };
    match transport {
        McpTransportConfig::Stdio { args, env, .. } => {
            args.iter_mut().for_each(|arg| *arg = unmask(arg));
            env.values_mut().for_each(|value| *value = unmask(value));
        }
        McpTransportConfig::Http { url, headers } | McpTransportConfig::Sse { url, headers } => {
            *url = unmask(url);
            headers
                .values_mut()
                .for_each(|value| *value = unmask(value));
        }
    }
}
