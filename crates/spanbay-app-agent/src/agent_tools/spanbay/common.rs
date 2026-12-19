//! Plumbing shared by the six SpanBay tools.
//!
//! The chat's SpanBay scope (workspace and default environment),
//! environments by name, the secret values of a workspace for the redaction step, the
//! collection and folder paths requests are listed under, the per-run call limits, and the
//! shape of a tool result (JSON text through [`redact_for_model`], errors as results).

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use spanbay_agent::agent::tools::ToolOutput;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_model::agent::tools::{
    ToolClass, ToolResultMeta, ToolResultView, ToolSource, ToolSpec,
};
use spanbay_model::agent::{ToolErrorCode, coded_error_text};
use spanbay_model::models::{Collection, EnvironmentVariable, Folder, Request, Workspace};
use spanbay_model::{Environment, EnvironmentId, WorkspaceId};
use spanbay_store::{agent, workspace};

use super::redact::{NamedSecret, redact_for_model};

/// The error a tool returns when its chat has no SpanBay workspace.
const UNBOUND: &str = "This chat is not bound to a SpanBay workspace, so requests and \
                       environments are out of reach. Ask the user to bind it from the chat \
                       header.";

/// The error a tool returns when the workspace its chat is bound to was deleted.
const WORKSPACE_DELETED: &str = "The SpanBay workspace this chat was bound to has been \
                                 deleted, so requests and environments are out of reach. Ask \
                                 the user to bind the chat to another workspace from the chat \
                                 header.";

/// The static spec of a SpanBay tool: reads are read-only and parallel-safe, writes are a barrier.
pub(super) fn tool_spec(
    name: &str,
    description: &str,
    class: ToolClass,
    destructive: bool,
    input_schema: Value,
) -> ToolSpec {
    let read = class == ToolClass::SpanBayRead;
    ToolSpec {
        name: name.to_owned(),
        description: description.to_owned(),
        input_schema,
        read_only: read,
        destructive,
        source: ToolSource::Builtin,
        class,
        parallel_safe: read,
    }
}

/// The SpanBay scope a chat acts in, fixed when the chat started.
pub(super) struct Scope {
    /// The workspace the chat is bound to.
    pub workspace: Workspace,
    /// The environment that was active then, the default of a send.
    pub environment_id: Option<String>,
}

impl Scope {
    /// `{id, name}` of the workspace, which every result names.
    pub(super) fn tag(&self) -> Value {
        json!({"id": self.workspace.id.as_str(), "name": self.workspace.name})
    }
}

/// The scope of `session_id`.
///
/// # Errors
/// [`AppError::Validation`] when the chat is unbound or its workspace was deleted.
pub(super) fn bound_scope(state: &AppState, session_id: &str) -> Result<Scope, AppError> {
    let store = state.db().conn()?;
    let binding = agent::session_spanbay_binding(&store, session_id)?
        .ok_or_else(|| AppError::validation(coded_error_text(ToolErrorCode::NotBound, UNBOUND)))?;
    let id = WorkspaceId::new(&binding.workspace_id)?;
    let workspace = workspace::get_workspace(&store, &id)?.ok_or_else(|| {
        AppError::validation(coded_error_text(
            ToolErrorCode::WorkspaceDeleted,
            WORKSPACE_DELETED,
        ))
    })?;
    Ok(Scope {
        workspace,
        environment_id: binding.environment_id,
    })
}

/// The environment `name` of the workspace (exact name first, then ignoring case); without a
/// name the chat's default one, if it still exists.
///
/// # Errors
/// [`AppError::Validation`] `No environment "<name>". Available: …` for an unknown name.
pub(super) fn find_environment(
    connection: &spanbay_store::DbConnection,
    workspace_id: &WorkspaceId,
    name: Option<&str>,
    default_id: Option<&str>,
) -> Result<Option<Environment>, AppError> {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return match default_id.map(EnvironmentId::new).transpose() {
            Ok(Some(id)) => Ok(workspace::get_environment(connection, workspace_id, &id)?),
            _ => Ok(None),
        };
    };
    let all = workspace::list_environments(connection, workspace_id.as_str())?;
    if let Some(found) = all
        .iter()
        .find(|environment| environment.name == name)
        .or_else(|| {
            all.iter()
                .find(|environment| environment.name.eq_ignore_ascii_case(name))
        })
    {
        return Ok(Some(found.clone()));
    }
    let names: Vec<&str> = all
        .iter()
        .map(|environment| environment.name.as_str())
        .collect();
    Err(AppError::validation(format!(
        "No environment \"{name}\". Available: {}.",
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    )))
}

fn push_secret_rows(secrets: &mut Vec<NamedSecret>, variables: &[EnvironmentVariable]) {
    for variable in variables.iter().filter(|variable| variable.is_secret) {
        for value in [variable.value.as_deref(), variable.local_value.as_deref()]
            .into_iter()
            .flatten()
            .filter(|value| !value.is_empty())
        {
            secrets.push(NamedSecret {
                name: variable.key.clone(),
                value: value.to_owned(),
            });
        }
    }
}

fn push_workspace_only_secrets(
    connection: &spanbay_store::DbConnection,
    workspace_id: &str,
    secrets: &mut Vec<NamedSecret>,
) -> Result<(), AppError> {
    for environment in workspace::list_environments(connection, workspace_id)? {
        push_secret_rows(secrets, &environment.variables);
    }
    push_secret_rows(
        secrets,
        &workspace::list_global_variables(connection, workspace_id)?,
    );
    for collection in workspace::list_collections(connection, workspace_id)? {
        push_secret_rows(secrets, &collection.variables);
    }
    Ok(())
}

fn push_app_global_secrets(
    connection: &spanbay_store::DbConnection,
    secrets: &mut Vec<NamedSecret>,
) -> Result<(), AppError> {
    push_secret_rows(secrets, &workspace::list_app_global_variables(connection)?);
    for profile in workspace::list_global_profiles(connection)? {
        push_secret_rows(secrets, &profile.variables);
    }
    Ok(())
}

/// Every secret variable value of the workspace (its environments, globals, collections) plus the
/// app-wide Global Vault (`app_globals`) and Global Profiles. Redaction masks all of them, not
/// just the environment a call uses.
///
/// # Errors
/// The store failure: a result is never built without its secrets.
pub fn workspace_secrets(
    connection: &spanbay_store::DbConnection,
    workspace_id: &str,
) -> Result<Vec<NamedSecret>, AppError> {
    let mut secrets = Vec::new();
    push_workspace_only_secrets(connection, workspace_id, &mut secrets)?;
    push_app_global_secrets(connection, &mut secrets)?;
    Ok(secrets)
}

/// The secret values of every workspace plus the app-wide Global Vault and Global Profiles, for
/// the app-wide tools.
///
/// # Errors
/// As [`workspace_secrets`].
pub fn all_secrets(connection: &spanbay_store::DbConnection) -> Result<Vec<NamedSecret>, AppError> {
    let mut secrets = Vec::new();
    push_app_global_secrets(connection, &mut secrets)?;
    for workspace in workspace::list_workspaces(connection)? {
        push_workspace_only_secrets(connection, workspace.id.as_str(), &mut secrets)?;
    }
    Ok(secrets)
}

/// Static notice substituted when the secret store cannot be read and free text cannot be
/// safely redacted before persisting or delivering it to the model or UI.
pub const REDACTION_UNAVAILABLE_NOTICE: &str =
    "[output withheld: secret store could not be read for redaction]";

/// Expanded Vault secret needles for model-bound redaction (same vocabulary as the agent tools'
/// redactor: global profile secrets, LLM provider API keys, proxy passwords, OAuth tokens, MCP
/// secrets, and workspace secrets). Must be called without holding a `state.db()` connection.
///
/// # Errors
/// [`AppError`] when the secret store cannot be read; callers must fail closed and withhold
/// unredacted free text.
pub fn vault_redaction_needles(state: &AppState) -> Result<Vec<String>, AppError> {
    state
        .secrets()
        .try_active_redaction_needles()
        .map(spanbay_agent_policy::secret_guard::expand_needles)
}

/// The collections and folders of a workspace, to name the place of a request.
pub(super) struct Tree {
    collections: Vec<Collection>,
    folders: HashMap<String, Folder>,
}

impl Tree {
    /// Loads the hierarchy of `workspace_id`.
    ///
    /// # Errors
    /// The store failure.
    pub(super) fn load(
        connection: &spanbay_store::DbConnection,
        workspace_id: &WorkspaceId,
    ) -> Result<Self, AppError> {
        let collections = workspace::list_collections(connection, workspace_id.as_str())?;
        let folders = workspace::list_workspace_folders(connection, workspace_id)?
            .into_iter()
            .map(|folder| (folder.id.as_str().to_owned(), folder))
            .collect();
        Ok(Self {
            collections,
            folders,
        })
    }

    /// The collections, in stored order.
    pub(super) fn collections(&self) -> &[Collection] {
        &self.collections
    }

    /// The folders of `collection_id` whose parent is `parent` (`None`: the top level).
    pub(super) fn children(&self, collection_id: &str, parent: Option<&str>) -> Vec<&Folder> {
        let mut found: Vec<&Folder> = self
            .folders
            .values()
            .filter(|folder| {
                folder.collection_id.as_str() == collection_id
                    && folder.parent_folder_id.as_ref().map(|id| id.as_str()) == parent
            })
            .collect();
        found.sort_by(|a, b| (a.position, &a.name).cmp(&(b.position, &b.name)));
        found
    }

    /// `Collection/Folder/Subfolder` of a request (the collection alone at the top level, empty
    /// for a loose request).
    pub(super) fn location(&self, request: &Request) -> String {
        let Some(collection_id) = request.collection_id.as_ref() else {
            return String::new();
        };
        let mut parts: Vec<&str> = Vec::new();
        let mut next = request.folder_id.as_ref().map(|id| id.as_str());
        // A cycle cannot be stored, but a bound keeps a damaged file from looping.
        for _ in 0..64 {
            let Some(folder) = next.and_then(|id| self.folders.get(id)) else {
                break;
            };
            parts.push(&folder.name);
            next = folder.parent_folder_id.as_ref().map(|id| id.as_str());
        }
        if let Some(collection) = self
            .collections
            .iter()
            .find(|collection| &collection.id == collection_id)
        {
            parts.push(&collection.name);
        }
        parts.reverse();
        parts.join("/")
    }

    /// `Collection/Folder/<request name>`, the `request_path` of a request.
    pub(super) fn full_path(&self, request: &Request) -> String {
        let location = self.location(request);
        if location.is_empty() {
            request.name.clone()
        } else {
            format!("{location}/{}", request.name)
        }
    }
}

/// How many calls of a tool one run may make (20 sends, 3 probes per turn).
pub(crate) struct RunLimit {
    tool: &'static str,
    limit: u32,
    counts: Mutex<HashMap<String, u32>>,
}

impl RunLimit {
    /// A limit of `limit` calls of `tool` per run.
    pub(crate) fn new(tool: &'static str, limit: u32) -> Self {
        Self {
            tool,
            limit,
            counts: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one call of the run `ctx` belongs to; `false` once the run used its allowance. The
    /// count lives on the run, so a resumed run goes on from the interrupted run's; a call
    /// outside a registered run counts here.
    pub(crate) fn take(&self, ctx: &spanbay_agent::agent::tools::ToolContext<'_>) -> bool {
        if let Some(run) = ctx.agent.and_then(|agent| agent.runs.get(ctx.run_id)) {
            return run.take_use(self.tool, self.limit);
        }
        let run_id = ctx.run_id;
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Old runs never come back: drop them rather than grow without bound.
        if counts.len() >= 256 && !counts.contains_key(run_id) {
            counts.clear();
        }
        let used = counts.entry(run_id.to_owned()).or_insert(0);
        if *used >= self.limit {
            return false;
        }
        *used += 1;
        true
    }

    /// The allowance of one run.
    pub(super) fn limit(&self) -> u32 {
        self.limit
    }
}

/// A successful result: `value` as JSON text through the redaction step, cut at `cap` bytes.
pub(super) fn json_output(value: &Value, secrets: &[NamedSecret], cap: usize) -> ToolOutput {
    // The result's own `view` object is the UI's link-out: the typed hint travels
    // beside the text, so UI and model can never disagree about it.
    let meta = value.get("view").and_then(|view| {
        serde_json::from_value::<ToolResultView>(view.clone())
            .ok()
            .map(|view| ToolResultMeta { view: Some(view) })
    });
    let mut output = ToolOutput::text(redact_for_model(&value.to_string(), secrets, cap));
    output.meta = meta;
    output
}

/// A failed call as an error result; the message passes the redaction step too.
pub(super) fn error_output(error: &AppError, secrets: &[NamedSecret]) -> ToolOutput {
    ToolOutput::error(redact_for_model(error.message(), secrets, 4 * 1024))
}

/// The `Timed out after <n> s.` result, behind a `timeout` code line.
pub(super) fn timed_out(seconds: u64) -> ToolOutput {
    ToolOutput::error(coded_error_text(
        ToolErrorCode::Timeout,
        &format!("Timed out after {seconds} s."),
    ))
}
