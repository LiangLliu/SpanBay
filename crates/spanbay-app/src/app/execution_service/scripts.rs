use tokio::task::spawn_blocking;

use spanbay_app_state::AppState;
use spanbay_base::cancel::{CancelToken, until_cancelled};
use spanbay_base::error::AppError;
use spanbay_executor::executor::ExecutionResult;
use spanbay_executor::scripts::{
    ScopeMutations, ScriptInfo, ScriptInput, ScriptLimits, ScriptMutations, ScriptOutput,
    ScriptPhase, ScriptSource, run_scripts,
};
use spanbay_model::script_result::{ConsoleEntry, ScriptError, ScriptTestResult};
use spanbay_model::{EnvironmentVariable, Request, WorkspaceId, folder_chain};
use spanbay_store::{workspace, write};

use super::context::{ExecutionContext, ExecutionMeta, blocking};

/// Collects the non-empty scripts of `phase` in execution order: collection, folders, request.
pub(crate) fn script_sources(
    context: &ExecutionContext,
    request: &Request,
    phase: ScriptPhase,
) -> Vec<ScriptSource> {
    let mut sources = Vec::new();
    if let Some(collection) = context.collection.as_ref() {
        let source = match phase {
            ScriptPhase::PreRequest => &collection.pre_request_script,
            ScriptPhase::PostResponse => &collection.test_script,
        };
        if !source.trim().is_empty() {
            sources.push(ScriptSource {
                label: format!("Collection · {}", collection.name),
                source: source.clone(),
            });
        }
    }

    for folder in folder_chain(request, &context.folders).folders {
        let source = match phase {
            ScriptPhase::PreRequest => &folder.pre_request_script,
            ScriptPhase::PostResponse => &folder.test_script,
        };
        if !source.trim().is_empty() {
            sources.push(ScriptSource {
                label: format!("Folder · {}", folder.name),
                source: source.clone(),
            });
        }
    }

    let source = match phase {
        ScriptPhase::PreRequest => &request.pre_request_script,
        ScriptPhase::PostResponse => &request.test_script,
    };
    if !source.trim().is_empty() {
        sources.push(ScriptSource {
            label: format!("Request · {}", request.name),
            source: source.clone(),
        });
    }

    sources
}

/// Tests, console output, error and run-control requests accumulated across script phases.
#[derive(Default)]
pub(crate) struct ScriptDiagnostics {
    pub(crate) tests: Vec<ScriptTestResult>,
    pub(crate) console: Vec<ConsoleEntry>,
    pub(crate) error: Option<ScriptError>,
    pub(crate) next_request: Option<Option<String>>,
}

impl ScriptDiagnostics {
    /// Moves the phase's diagnostics out of `output`, leaving its request/variables intact.
    pub(crate) fn merge(&mut self, output: &mut ScriptOutput) {
        self.tests.append(&mut output.tests);
        self.console.append(&mut output.console);
        if output.error.is_some() {
            self.error = output.error.take();
        }
        if output.next_request.is_some() {
            self.next_request = output.next_request.take();
        }
    }

    /// Applies `output`'s variable and cookie changes to `context` and the store, and merges
    /// its diagnostics.
    pub(crate) async fn apply_output(
        &mut self,
        state: &AppState,
        workspace_id: &WorkspaceId,
        before: ExecutionContext,
        context: &mut ExecutionContext,
        output: &mut ScriptOutput,
        store_cookies: bool,
    ) -> Result<(), AppError> {
        apply_script_variables(context, output);
        persist_script_cookies(state, workspace_id, output, store_cookies).await;
        let saved =
            persist_variables_blocking(state, workspace_id, before, context, &output.mutations)
                .await;
        self.merge(output);
        saved
    }

    /// Runs `pre_scripts`, persists variable and cookie mutations, updates `request`, and
    /// returns `Ok(Ok(()))` on success, `Err` when cancelled or refused by confirmation, or
    /// `Ok(Err(script_err))` when a script or variable persistence failed.
    #[expect(
        clippy::too_many_arguments,
        reason = "pre-script orchestration binds state, scripts, request, context, meta, cancel, limits, and cookie persistence"
    )]
    pub(crate) async fn run_pre_request(
        &mut self,
        state: &AppState,
        pre_scripts: Vec<ScriptSource>,
        request: &mut Request,
        context: &mut ExecutionContext,
        meta: &ExecutionMeta,
        cancel: Option<&CancelToken>,
        limits: ScriptLimits,
        store_cookies: bool,
    ) -> Result<Result<(), AppError>, AppError> {
        let before = context.variable_scopes();
        let input = script_input(
            ScriptPhase::PreRequest,
            pre_scripts,
            request,
            None,
            context,
            meta,
            cancel,
            limits,
        );
        let mut output = run_script_phase(input, cancel).await?;
        let refused = output.confirmation_required.take();
        let saved = self
            .apply_output(
                state,
                &request.workspace_id,
                before,
                context,
                &mut output,
                store_cookies && request.network_options.send_cookies,
            )
            .await;
        *request = output.request;
        if let Some(message) = refused {
            return Err(AppError::confirmation_required(message));
        }
        if let Some(error) = self.error.take() {
            let message = format!(
                "pre-request script failed in {}: {}",
                error.source, error.message
            );
            let message = match saved {
                Ok(()) => message,
                Err(persist_err) => {
                    format!("{message}; failed to persist pre-request variables: {persist_err}")
                }
            };
            return Ok(Err(AppError::validation(message).coded(
                spanbay_base::error::ErrorCode::ScriptFailed,
                error.source,
            )));
        }
        if let Err(error) = saved {
            let message = format!("failed to persist pre-request variables: {error}");
            return Ok(Err(super::pipeline::persist_failure(&error, message)));
        }
        Ok(Ok(()))
    }

    /// Runs `post_scripts` on `response` (with optional `ai` payload), persists variable and
    /// cookie mutations, records any persistence failure into `self`, and returns the updated
    /// response.
    #[expect(
        clippy::too_many_arguments,
        reason = "post-script orchestration binds state, scripts, request, response, ai payload, context, meta, cancel, limits, and cookie persistence"
    )]
    pub(crate) async fn run_post_response(
        &mut self,
        state: &AppState,
        post_scripts: Vec<ScriptSource>,
        request: &Request,
        mut response: ExecutionResult,
        ai: Option<spanbay_model::ai_request::AiScriptResult>,
        context: &mut ExecutionContext,
        meta: &ExecutionMeta,
        cancel: Option<&CancelToken>,
        limits: ScriptLimits,
        store_cookies: bool,
    ) -> Result<ExecutionResult, AppError> {
        let before = context.variable_scopes();
        let mut input = script_input(
            ScriptPhase::PostResponse,
            post_scripts,
            request,
            Some(response),
            context,
            meta,
            cancel,
            limits,
        );
        input.ai = ai;
        let mut output = run_script_phase(input, cancel).await?;
        response = output
            .response
            .take()
            .ok_or_else(|| AppError::internal("post-response script runtime lost the response"))?;
        let saved = self
            .apply_output(
                state,
                &request.workspace_id,
                before,
                context,
                &mut output,
                store_cookies && request.network_options.send_cookies,
            )
            .await;
        if let Err(error) = saved {
            let message = format!("failed to persist post-response variables: {error}");
            let source = "Script variable persistence".to_owned();
            self.console.push(ConsoleEntry {
                level: spanbay_model::script_result::ConsoleLevel::Error,
                message: message.clone(),
                source: source.clone(),
            });
            if self.error.is_none() {
                self.error = Some(ScriptError { source, message });
            }
        }
        Ok(response)
    }

    /// Applies `setNextRequest` run-control state onto `response`.
    pub(crate) fn apply_next_request(&self, response: &mut ExecutionResult) {
        match &self.next_request {
            Some(Some(name)) => response.next_request = Some(name.clone()),
            Some(None) => response.stop_run = true,
            None => {}
        }
    }
}

/// Runs one script phase on a worker thread; [`AppError::Cancelled`] when `cancel` fires first.
///
/// The OS thread cannot be killed: a cancelled script finishes in the background and its output
/// (including variable changes) is discarded.
pub(crate) async fn run_script_phase(
    input: ScriptInput,
    cancel: Option<&CancelToken>,
) -> Result<ScriptOutput, AppError> {
    until_cancelled(cancel, spawn_blocking(move || run_scripts(input)))
        .await
        .ok_or_else(AppError::cancelled)?
        .map_err(|error| AppError::internal(format!("script worker failed: {error}")))
}

/// Builds the script runtime input for `phase` from the request, optional response and context.
#[allow(clippy::too_many_arguments)]
pub(crate) fn script_input(
    phase: ScriptPhase,
    scripts: Vec<ScriptSource>,
    request: &Request,
    response: Option<ExecutionResult>,
    context: &ExecutionContext,
    meta: &ExecutionMeta,
    cancel: Option<&CancelToken>,
    limits: ScriptLimits,
) -> ScriptInput {
    ScriptInput {
        phase,
        scripts,
        request: request.clone(),
        response,
        // The AI run pipeline sets this on its own input after calling `script_input`.
        ai: None,
        environment: context.environment.clone(),
        collection_variables: context
            .collection
            .as_ref()
            .map(|collection| collection.variables.clone())
            .unwrap_or_default(),
        globals: context.globals.clone(),
        global_profile_vars: context.global_profile_vars.clone(),
        app_globals: context.app_globals.clone(),
        local: context.local.clone(),
        local_secrets: context.local_secrets.clone(),
        cancel: cancel.cloned(),
        iteration_data: meta.data.clone(),
        cookie_jar: context.cookie_jar.clone(),
        info: ScriptInfo {
            request_name: request.name.clone(),
            request_id: request.id.as_str().to_owned(),
            iteration: meta.iteration,
            iteration_count: meta.iteration_count,
            event_name: phase.event_name().to_owned(),
        },
        limits,
        confirmed: meta.confirmed == Some(true),
    }
}

/// Copies the variable scopes a script left behind onto `context`.
pub(crate) fn apply_script_variables(context: &mut ExecutionContext, output: &ScriptOutput) {
    if let Some(collection) = context.collection.as_mut() {
        collection.variables = output.collection_variables.clone();
    }
    context.globals = output.globals.clone();
    context.local = output.local.clone();
    // `pm.cookies.jar()` writes reach the main request of this send.
    context.cookie_jar = output.cookie_jar.clone();
    if output.environment.is_some() {
        context.environment = output.environment.clone();
    }
}

/// Persists the cookies `pm.cookies.jar()` set or removed when `enabled` (the send stores
/// cookies and the request uses the jar); a failure is logged, as for response cookies.
pub(crate) async fn persist_script_cookies(
    state: &AppState,
    workspace_id: &WorkspaceId,
    output: &ScriptOutput,
    enabled: bool,
) {
    if !enabled || (output.cookie_writes.is_empty() && output.cookie_deletes.is_empty()) {
        return;
    }
    let (workspace, writes, deletes) = (
        workspace_id.clone(),
        output.cookie_writes.clone(),
        output.cookie_deletes.clone(),
    );
    let saved = blocking(state, move |state| {
        let store = state.db().conn()?;
        write(&store, |tx| -> Result<_, AppError> {
            if !writes.is_empty() {
                workspace::save_cookie_jar_entries(tx, workspace.as_str(), &writes)?;
            }
            if !deletes.is_empty() {
                workspace::delete_cookie_jar_entries(tx, workspace.as_str(), &deletes)?;
            }
            Ok(())
        })
    })
    .await;
    if let Err(error) = saved {
        spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Error,
            "execution.cookies",
            &format!("failed to persist script cookies: {error}"),
        );
    }
}

/// Applies a script's variable mutations to `current`; fails if the stored scope changed meanwhile.
fn merge_script_variables(
    before: &[EnvironmentVariable],
    after: &[EnvironmentVariable],
    current: &mut Vec<EnvironmentVariable>,
    mutations: &ScopeMutations,
    scope: &str,
) -> Result<bool, AppError> {
    if mutations.cleared {
        if current.as_slice() != before {
            return Err(AppError::conflict(format!(
                "{scope} variables changed concurrently"
            )));
        }
        if current.as_slice() != after {
            *current = after.to_vec();
            return Ok(true);
        }
        return Ok(false);
    }
    let mut changed = false;
    for key in &mutations.keys {
        let old: Vec<_> = before.iter().filter(|v| v.key == key.as_str()).collect();
        let new: Vec<_> = after.iter().filter(|v| v.key == key.as_str()).collect();
        let saved: Vec<_> = current.iter().filter(|v| v.key == key.as_str()).collect();
        if saved != old {
            return Err(AppError::conflict(format!(
                "{scope} variable {key} changed concurrently"
            )));
        }
        if saved != new {
            let position = current
                .iter()
                .position(|v| v.key == key.as_str())
                .unwrap_or(current.len());
            current.retain(|v| v.key != key.as_str());
            current.splice(position..position, new.into_iter().cloned());
            changed = true;
        }
    }
    Ok(changed)
}

/// Persists collection, environment and global variable changes made by a script.
#[cfg(test)]
pub(crate) fn persist_script_state(
    state: &AppState,
    request: &Request,
    before: &ExecutionContext,
    after: &ExecutionContext,
    mutations: &ScriptMutations,
) -> Result<(), AppError> {
    persist_variables(
        state,
        request.workspace_id.as_str(),
        before,
        after,
        mutations,
    )
}

/// Whether `mutations` touched any persistent variable scope.
fn changes_variables(mutations: &ScriptMutations) -> bool {
    [
        &mutations.collection,
        &mutations.environment,
        &mutations.globals,
    ]
    .iter()
    .any(|scope| scope.cleared || !scope.keys.is_empty())
}

/// [`persist_variables`] on a blocking worker; nothing is read or written when the script
/// changed no variable. `before` and `after` come from [`ExecutionContext::variable_scopes`].
pub(crate) async fn persist_variables_blocking(
    state: &AppState,
    workspace_id: &WorkspaceId,
    before: ExecutionContext,
    after: &ExecutionContext,
    mutations: &ScriptMutations,
) -> Result<(), AppError> {
    if !changes_variables(mutations) {
        return Ok(());
    }
    let (workspace_id, after, mutations) = (
        workspace_id.clone(),
        after.variable_scopes(),
        mutations.clone(),
    );
    blocking(state, move |state| {
        persist_variables(state, workspace_id.as_str(), &before, &after, &mutations)
    })
    .await
}

/// Persists collection, environment, and global variable changes for `workspace_id`.
fn persist_variables(
    state: &AppState,
    workspace_id: &str,
    before: &ExecutionContext,
    after: &ExecutionContext,
    mutations: &ScriptMutations,
) -> Result<(), AppError> {
    // Reading the current rows, merging the script's changes and saving are one transaction:
    // a concurrent save cannot be overwritten by a stale merge.
    state.db().write(|tx| -> Result<(), AppError> {
        let mut collection_to_save = None;
        if let (Some(old), Some(new)) = (&before.collection, &after.collection)
            && (mutations.collection.cleared || !mutations.collection.keys.is_empty())
        {
            let mut current = workspace::get_collection(tx, &old.workspace_id, &old.id)?
                .ok_or_else(|| {
                    AppError::not_found(format!(
                        "collection {} was deleted during script execution",
                        old.id.as_str()
                    ))
                })?;
            if merge_script_variables(
                &old.variables,
                &new.variables,
                &mut current.variables,
                &mutations.collection,
                "collection",
            )? {
                collection_to_save = Some(current);
            }
        }
        let mut environment_to_save = None;
        if let (Some(old), Some(new)) = (&before.environment, &after.environment)
            && (mutations.environment.cleared || !mutations.environment.keys.is_empty())
        {
            let mut current = workspace::get_environment(tx, &old.workspace_id, &old.id)?
                .ok_or_else(|| {
                    AppError::not_found(format!(
                        "environment {} was deleted during script execution",
                        old.id.as_str()
                    ))
                })?;
            if merge_script_variables(
                &old.variables,
                &new.variables,
                &mut current.variables,
                &mutations.environment,
                "environment",
            )? {
                environment_to_save = Some(current);
            }
        }
        let mut globals_to_save = None;
        if mutations.globals.cleared || !mutations.globals.keys.is_empty() {
            let mut current = workspace::list_global_variables(tx, workspace_id)?;
            if merge_script_variables(
                &before.globals,
                &after.globals,
                &mut current,
                &mutations.globals,
                "global",
            )? {
                globals_to_save = Some(current);
            }
        }
        Ok(workspace::save_script_state(
            tx,
            workspace_id,
            collection_to_save.as_ref(),
            environment_to_save.as_ref(),
            globals_to_save.as_deref(),
        )?)
    })
}
