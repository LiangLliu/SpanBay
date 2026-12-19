//! The host's steps of the per-call pipeline: inspect, permission, execute, redact and spill.
//!
//! `spanbay_agent::agent::runner` orders the steps of every tool call (inspect → permission →
//! gate → execute → redact → spill → envelope → persist → audit → event); this module carries
//! out the ones that need the app: [`ServiceHost::plan`] (inspect and permission, with the
//! board's declared writes and the outbound guards), [`ServiceHost::execute`] (the tool with its
//! live output redacted for the whole execution), [`ServiceHost::redact_parts`] and
//! [`ServiceHost::spill`]. The gate step is in `gates`.

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use spanbay_agent::agent::runner::{AskInfo, ToolCall, ToolPlan, Verdict};
use spanbay_agent::agent::tool_output_files::{SpillCaps, write_spill};
use spanbay_agent::agent::tools::{AgentTool, ToolContext, ToolEvent, ToolOutput};
use spanbay_agent_policy::permissions::{
    DecisionLayer, Outcome, PermissionDecision, PermissionEnv, PermissionQuery, approval_card,
    evaluate_permission, shell_remote_reason,
};
use spanbay_agent_policy::secret_guard::StreamRedactor;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::secrets::redact_secrets;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::permissions::PermissionAction;
use spanbay_model::agent::tools::{CallInspection, OutputStream, SHELL, ToolSource, ToolSpec};
use spanbay_model::agent::{AgentEvent, ToolErrorCode, coded_error_text};
use spanbay_store::agent;

use super::super::changes::{apply_journaled, journals};
use super::super::resolve::{Resolved, plan_allows};
use super::super::tools::Role;
use super::{ServiceHost, blocking, session_mode_checked};

/// Why Plan mode refuses a call.
const PLAN_REFUSAL: &str = "Plan mode is read-only";
/// Why a repeated unknown call from before a restart always asks.
const RESUME_REPEAT_REASON: &str =
    "this repeats a call that may already have taken effect before the app restarted";
/// Size of one call's output the live view streams; the rest is in the call's result.
pub(super) const LIVE_OUTPUT_BYTES: usize = 256 * 1024;
/// The note that ends a call's live output once [`LIVE_OUTPUT_BYTES`] streamed.
pub(super) const LIVE_OUTPUT_CUT: &str =
    "\n[live output stops here; the full output is in the result]\n";

/// The part of a chunk of `text` the live view still streams when `before` bytes of the call
/// already went: the whole chunk under the budget, its head plus the note at the crossing, nothing
/// after.
pub(super) fn live_output_share(before: usize, text: String) -> Option<String> {
    if before >= LIVE_OUTPUT_BYTES {
        return None;
    }
    let room = LIVE_OUTPUT_BYTES - before;
    if text.len() <= room {
        return Some(text);
    }
    let cut = text.floor_char_boundary(room);
    Some(format!("{}{LIVE_OUTPUT_CUT}", &text[..cut]))
}

/// Whether a call of the tool `spec` can change the chat's folder without the file journal:
/// processes (`shell` and its kin) and MCP tools.
fn changes_files_unjournaled(spec: &ToolSpec) -> bool {
    spec.class == spanbay_model::agent::tools::ToolClass::Exec
        || matches!(spec.source, ToolSource::Mcp { .. })
}

fn parse_arguments(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(text).map_err(|error| {
        coded_error_text(
            ToolErrorCode::InvalidArguments,
            &format!("The arguments are not valid JSON: {error}"),
        )
    })
}

/// `low`, `medium` or `high`.
fn risk_name(level: spanbay_model::agent::permissions::RiskLevel) -> &'static str {
    use spanbay_model::agent::permissions::RiskLevel;
    match level {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
    }
}

/// Cached `(raw_needles, base64_expanded_needles)` for `>= 8`-char output redaction so
/// `expand_needles` only re-runs when the secret store's values actually change.
pub(super) type ExpandedNeedlesCache = Mutex<Option<(Vec<String>, Arc<[String]>)>>;

/// Loads active redaction needles (`>= 8` chars) on a blocking thread, returning the cached
/// base64-expanded slice when unchanged. Fails closed (clears cache and logs) on store errors.
fn load_expanded_needles(state: &AppState, cache: &ExpandedNeedlesCache) -> Option<Arc<[String]>> {
    match state.secrets().try_active_redaction_needles() {
        Ok(raw) => {
            let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((prev, expanded)) = guard.as_ref()
                && *prev == raw
            {
                return Some(Arc::clone(expanded));
            }
            let expanded: Arc<[String]> =
                spanbay_agent_policy::secret_guard::expand_needles(raw.clone()).into();
            *guard = Some((raw, Arc::clone(&expanded)));
            Some(expanded)
        }
        Err(error) => {
            *cache.lock().unwrap_or_else(PoisonError::into_inner) = None;
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.redaction",
                &format!(
                    "secret store unreadable, tool output withheld: {}",
                    error.message()
                ),
            );
            None
        }
    }
}

/// A plan that refuses or rejects a call before the permission layers decide.
fn early_plan(class: spanbay_model::agent::tools::ToolClass, verdict: Verdict) -> Box<ToolPlan> {
    let decided_by = matches!(verdict, Verdict::Refuse(_)).then(|| "plan".to_owned());
    Box::new(ToolPlan {
        class,
        risk: "low",
        parallel_safe: false,
        verdict,
        decided_by,
    })
}

impl ServiceHost {
    /// Steps 1 and 2 of the pipeline: admits the call (tool, Plan mode, arguments), has the tool
    /// inspect it and decides it.
    pub(super) async fn plan(&self, call: &ToolCall) -> ToolPlan {
        let resolved = self.resolved();
        let (tool, arguments) = match self.admit(call, &resolved) {
            Ok(admitted) => admitted,
            Err(plan) => return *plan,
        };
        let spec = tool.spec();
        match self.inspect(call, tool, arguments, &resolved).await {
            Ok(inspection) => self.permit(call, spec, inspection, &resolved).await,
            Err(error) => ToolPlan {
                class: spec.class,
                risk: "low",
                parallel_safe: spec.parallel_safe,
                verdict: Verdict::Invalid(error.message().to_owned()),
                decided_by: None,
            },
        }
    }

    /// The tool `call` names and its arguments, or the plan of a call that cannot run: a
    /// sub-agent's question, an unknown tool, a write in Plan mode, arguments that are no JSON.
    fn admit<'r>(
        &self,
        call: &ToolCall,
        resolved: &'r Resolved,
    ) -> Result<(&'r Arc<dyn AgentTool>, Value), Box<ToolPlan>> {
        let internal = spanbay_model::agent::tools::ToolClass::Internal;
        if call.name == spanbay_agent::agent::tools::ask_user::ASK_USER && self.role != Role::Main {
            return Err(early_plan(
                internal,
                Verdict::Invalid(crate::agent_tools::subagent::ASK_REFUSAL.to_owned()),
            ));
        }
        let plan_active = || self.state.agent.plan_active(&self.session.id);
        let Some(tool) = resolved.registry.get(&call.name) else {
            // Plan mode removes the write tools from the list; a call to one is refused, not
            // "unknown".
            if plan_active() {
                return Err(early_plan(
                    internal,
                    Verdict::Refuse(PLAN_REFUSAL.to_owned()),
                ));
            }
            return Err(early_plan(
                internal,
                Verdict::Invalid(super::super::tools::unknown_tool_text(
                    &call.name,
                    &resolved.registry,
                    &self.session.disabled_tools,
                    resolved.fingerprint.bound,
                )),
            ));
        };
        let spec = tool.spec();
        if self.role == Role::Main && plan_active() && !plan_allows(spec) {
            return Err(early_plan(
                spec.class,
                Verdict::Refuse(PLAN_REFUSAL.to_owned()),
            ));
        }
        match parse_arguments(&call.arguments) {
            Ok(arguments) => Ok((tool, arguments)),
            Err(text) => Err(early_plan(internal, Verdict::Invalid(text))),
        }
    }

    /// Step 1: the tool's own classification of the call, on the blocking pool.
    async fn inspect(
        &self,
        call: &ToolCall,
        tool: &Arc<dyn AgentTool>,
        arguments: Value,
        resolved: &Resolved,
    ) -> Result<CallInspection, AppError> {
        let (tool, run, settings, session_id, call_id, workspace, result_cap) = (
            Arc::clone(tool),
            Arc::clone(&self.run),
            Arc::clone(&self.settings),
            self.session.id.clone(),
            call.id.clone(),
            resolved.workspace.clone(),
            spanbay_agent::agent::runner::RunHost::result_cap_bytes(self),
        );
        blocking(&self.state, move |state| {
            let ctx = ToolContext {
                host: Some(state as &(dyn std::any::Any + Send + Sync)),
                control: None,
                data_root: state.data_dirs().map(|dirs| dirs.root.as_path()),
                agent: Some(&state.agent),
                db: Some(state.db()),
                secrets: Some(state.secrets().as_ref()),
                settings: &settings,
                session_id: &session_id,
                run_id: &run.run_id,
                call_id: &call_id,
                workspace_dir: workspace.as_deref(),
                cancel: &run.cancel,
                output: None,
                events: None,
                processes: &state.agent.processes,
                read_hashes: &state.agent.read_hashes,
                result_cap,
            };
            tool.inspect(&ctx, &arguments)
        })
        .await
        .and_then(|result| result)
    }

    /// Step 2: the permission of an inspected call. The board's declared writes, the outbound
    /// secret and provenance guards and the folder's other runs are applied first, then the
    /// permission layers decide (`spanbay_agent_policy::permissions`).
    async fn permit(
        &self,
        call: &ToolCall,
        spec: &ToolSpec,
        mut inspection: CallInspection,
        resolved: &Resolved,
    ) -> ToolPlan {
        let mut risk = if inspection.destructive {
            "high"
        } else if inspection.read_only {
            "low"
        } else {
            "medium"
        };
        // The safety list and the auto-run switch are read now, not from the run's snapshot: a
        // pattern added mid-run applies to the next call. Sub-agents evaluate chat-scoped rules
        // against their parent chat so parent Block/Allow rules always apply.
        let live = self.state.settings();
        let (session_id, rules_chat_id, blocked) = (
            self.session.id.clone(),
            self.effective_chat_id().to_owned(),
            live.ai.agent.blocked_commands.clone(),
        );
        let is_fetch = call.name == crate::agent_tools::web::FETCH_URL;
        let is_web_egress = is_fetch || call.name == crate::agent_tools::web::WEB_SEARCH;
        let touches_files = (spec.class == spanbay_model::agent::tools::ToolClass::Edit
            && !inspection.read_only)
            || call.name == "read_file";
        let root = self.root();
        let active = self.state.agent.runs.active_runs();
        // Runs of this run's own tree (a board's sibling nodes) share the folder by design:
        // declared writes, the read-before-write hashes and the folder write lock keep them
        // apart, so they never force an ask.
        let other_sessions: Vec<String> = if touches_files && resolved.workspace.is_some() {
            active
                .iter()
                .filter(|r| {
                    r.run_id != root.run_id
                        && r.parent_run_id.as_deref() != Some(root.run_id.as_str())
                })
                .map(|r| r.session_id.clone())
                .collect()
        } else {
            Vec::new()
        };
        let folder_key = (!other_sessions.is_empty())
            .then(|| {
                resolved
                    .workspace
                    .as_deref()
                    .map(spanbay_base::platform::normalize_display_path)
            })
            .flatten();
        // A board node's file change is checked against the files its node declared.
        let node_task = (matches!(self.role, Role::Node(_)) && !inspection.writes.is_empty())
            .then(|| self.run.board_node())
            .flatten();
        let loaded = blocking(&self.state, move |state| -> Result<_, AppError> {
            // Read outbound guard needles BEFORE borrowing `state.db()` so in-memory stores
            // (`Backend::Shared`) never contend with themselves.
            let fetch_needles = is_web_egress.then(|| {
                state.secrets().try_redaction_needles_at_least(
                    spanbay_agent_policy::secret_guard::MIN_SECRET_CHARS,
                )
            });
            let store = state.db().conn()?;
            let rules = agent::list_permission_rules(&store, Some(&rules_chat_id))?;
            let policies = agent::list_tool_policy(&store)?;
            let mode = session_mode_checked(&store, &session_id)?;
            let declared = match node_task {
                Some(task_id) => agent::board_task_writes(&store, &task_id)?,
                None => None,
            };
            let same_folder_run = if let Some(folder_key) = folder_key {
                let mut clash = false;
                for other_session in other_sessions {
                    let session = agent::get_agent_session(&store, &other_session)?;
                    if session
                        .and_then(|session| session.workspace_dir)
                        .is_some_and(|dir| {
                            std::path::Path::new(&spanbay_base::platform::normalize_display_path(
                                std::path::Path::new(&dir),
                            )) == std::path::Path::new(&folder_key)
                        })
                    {
                        clash = true;
                        break;
                    }
                }
                clash
            } else {
                false
            };
            Ok((
                rules,
                policies,
                mode,
                same_folder_run,
                fetch_needles,
                declared,
            ))
        })
        .await;
        let (rules, policies, loaded_mode, same_folder_run, fetch_needles, declared) = match loaded
        {
            Ok(Ok(data)) => data,
            Ok(Err(error)) | Err(error) => {
                spanbay_base::logging::log_line(
                    spanbay_base::logging::LogLevel::Error,
                    "agent.permissions",
                    &format!(
                        "refusing tool `{}`: failed to load permission policy: {error}",
                        call.name
                    ),
                );
                return ToolPlan {
                    class: spec.class,
                    risk,
                    parallel_safe: false,
                    verdict: Verdict::Refuse(
                        "Blocked: permission rules could not be loaded from storage.".to_owned(),
                    ),
                    decided_by: Some("error:policy_load".to_owned()),
                };
            }
        };
        // A node that declared no files is not held to a list (its writes are not scheduled
        // apart either); one that did may change only those files and folders.
        if let Some(declared) = declared.filter(|declared| !declared.is_empty())
            && let Some(path) = inspection
                .writes
                .iter()
                .find(|path| !super::super::board_scheduler::declared_write(&declared, path))
        {
            return ToolPlan {
                class: spec.class,
                risk,
                parallel_safe: false,
                verdict: Verdict::Refuse(format!(
                    "Blocked: this board node may change only the files it declared ({}); {path} is not one of them. Leave it unchanged and say in your report what else needs changing.",
                    declared.join(", ")
                )),
                decided_by: Some("board_writes".to_owned()),
            };
        }
        let data_dir = self.canonical_data_dir.clone();
        let home = self.canonical_home.clone();
        let mode = loaded_mode.unwrap_or(self.session.permission_mode);
        if is_web_egress {
            let needles = match fetch_needles {
                Some(Ok(needles)) => Some(needles),
                Some(Err(error)) => {
                    spanbay_base::logging::log_line(
                        spanbay_base::logging::LogLevel::Warn,
                        "agent.redaction",
                        &format!(
                            "secret store unreadable, blocking outbound tool call: {}",
                            error.message()
                        ),
                    );
                    None
                }
                None => None,
            };
            if is_fetch {
                self.guard_fetch_with_needles(&mut inspection, needles.as_deref());
            } else if let Some(subject) = inspection.arg_subject.as_deref() {
                match needles.as_deref() {
                    Some(needles) => {
                        if let Some(refusal) =
                            spanbay_agent_policy::secret_guard::refusal_if_secret(subject, needles)
                        {
                            inspection.hard_block = Some(refusal.to_owned());
                        }
                    }
                    None => {
                        inspection.hard_block = Some(
                            "Blocked: outbound request cannot be checked for secrets because the secret store could not be read."
                                .to_owned(),
                        );
                    }
                }
            }
        } else if call.name == SHELL {
            self.guard_shell_remote(&mut inspection);
        }
        // A call that may already have taken effect before the restart is not repeated on the
        // model's word alone, in any mode.
        let repeats_unknown = self.repeats_unknown(call);
        if inspection.always_ask.is_none() && repeats_unknown {
            inspection.always_ask = Some(RESUME_REPEAT_REASON.to_owned());
            inspection.ask_code = Some("resume_repeat");
        }
        let policies: std::collections::HashMap<String, PermissionAction> = policies
            .into_iter()
            .map(|policy| (policy.tool_key, policy.policy))
            .collect();
        let tree_sessions: std::collections::HashSet<String> = {
            let mut ids: std::collections::HashSet<String> = active
                .into_iter()
                .filter(|r| {
                    r.run_id == root.run_id
                        || r.parent_run_id.as_deref() == Some(root.run_id.as_str())
                })
                .map(|r| r.session_id.clone())
                .collect();
            ids.insert(self.session.id.clone());
            ids.insert(self.effective_chat_id().to_owned());
            ids
        };
        let folder_busy = same_folder_run
            || resolved
                .workspace
                .as_deref()
                .is_some_and(|folder| self.state.agent.processes.running_in_folder(folder))
            || self.state.agent.processes.list(None).iter().any(|process| {
                process.state == spanbay_agent::agent::tools::process::ProcessState::Running
                    && tree_sessions.contains(&process.session_id)
            });
        let query = PermissionQuery {
            session_id: self.effective_chat_id(),
            workspace_dir: resolved.workspace.as_deref(),
            tool_name: &call.name,
            spec,
            inspection: &inspection,
            policy: mode,
            env: PermissionEnv {
                folder_busy,
                data_dir: data_dir.as_deref(),
                home: home.as_deref(),
            },
        };
        let mut decision = evaluate_permission(&rules, &policies, &blocked, &query);
        // Internal tools bypass `forced_reason` so stray rules never prompt on `todo_write` or
        // `task`, but a repeated unknown side-effecting call (like `board_create` or
        // `board_propose_change`) must still ask in every mode.
        if repeats_unknown && decision.outcome == Outcome::Allow {
            decision = PermissionDecision {
                outcome: Outcome::Ask,
                layer: DecisionLayer::ForcedAsk,
                reason: RESUME_REPEAT_REASON.to_owned(),
                rule_not_used: decision.rule_not_used,
                decided_by: "forced:resume_repeat".to_owned(),
                why_code: Some("resume_repeat"),
            };
        }
        let decided_by = Some(decision.decided_by.clone());
        let verdict = match decision.outcome {
            Outcome::Allow => Verdict::Run,
            Outcome::Block => Verdict::Refuse(decision.reason),
            Outcome::Ask => {
                let card = approval_card(&query, &decision);
                risk = risk_name(card.risk);
                Verdict::Ask(AskInfo {
                    reason: decision.reason,
                    class: spec.class,
                    read_only: inspection.read_only,
                    destructive: inspection.destructive,
                    preview: inspection.preview.clone(),
                    card: Some(Box::new(card)),
                    risk,
                })
            }
        };
        ToolPlan {
            class: spec.class,
            risk,
            parallel_safe: spec.parallel_safe,
            verdict,
            decided_by,
        }
    }

    /// Loads expanded redaction needles (`>= 8` chars) on the blocking pool using the per-host
    /// cache; returns `None` (fail closed) if the secret store cannot be read.
    async fn redaction_needles(&self) -> Option<Arc<[String]>> {
        let cache = Arc::clone(&self.expanded_needles_cache);
        blocking(&self.state, move |state| {
            load_expanded_needles(state, &cache)
        })
        .await
        .ok()
        .flatten()
    }

    /// `fetch_url` checks that need the run: a known secret (`>= 4` chars) is refused before any
    /// card, and a host no trusted source named asks first in every mode.
    fn guard_fetch_with_needles(
        &self,
        inspection: &mut CallInspection,
        needles: Option<&[String]>,
    ) {
        let Some(url) = inspection.arg_subject.clone() else {
            return;
        };
        let Some(needles) = needles else {
            inspection.hard_block = Some(
                "Blocked: outbound URL cannot be checked for secrets because the secret store could not be read."
                    .to_owned(),
            );
            return;
        };
        if let Some(refusal) = spanbay_agent_policy::secret_guard::refusal_if_secret(&url, needles)
        {
            inspection.hard_block = Some(refusal.to_owned());
            return;
        }
        let seen = self
            .seen_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .covers(&url);
        if inspection.always_ask.is_none() && !seen {
            inspection.always_ask = Some(
                "this host did not appear in your messages, attachments or this run's web search results"
                    .to_owned(),
            );
            inspection.ask_code = Some("url_provenance");
        }
    }

    /// Async convenience wrapper for [`Self::guard_fetch_with_needles`] used by unit tests.
    #[cfg(test)]
    pub(super) async fn guard_fetch(&self, inspection: &mut CallInspection) {
        let loaded = blocking(&self.state, |state| {
            state.secrets().try_redaction_needles_at_least(
                spanbay_agent_policy::secret_guard::MIN_SECRET_CHARS,
            )
        })
        .await;
        let needles = match loaded {
            Ok(Ok(needles)) => Some(needles),
            Ok(Err(error)) | Err(error) => {
                spanbay_base::logging::log_line(
                    spanbay_base::logging::LogLevel::Warn,
                    "agent.redaction",
                    &format!(
                        "secret store unreadable, blocking outbound tool call: {}",
                        error.message()
                    ),
                );
                None
            }
        };
        self.guard_fetch_with_needles(inspection, needles.as_deref());
    }

    /// `shell`: a command that contacts a remote host the user's messages, attachments or this
    /// run's web search results never named asks first, as a fetch of that host would. (URL query
    /// secret checking runs once in `ShellTool::inspect` on the blocking pool.)
    pub(super) fn guard_shell_remote(&self, inspection: &mut CallInspection) {
        if inspection.always_ask.is_some() {
            return;
        }
        let Some(command) = inspection.arg_subject.as_deref() else {
            return;
        };
        let reason = {
            let seen = self
                .seen_hosts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            shell_remote_reason(command, &seen)
        };
        if let Some(reason) = reason {
            inspection.always_ask = Some(reason);
            inspection.ask_code = Some("shell_remote");
        }
    }

    /// Step 4: runs `call`. The live view streams the first [`LIVE_OUTPUT_BYTES`] of its output
    /// through one stateful redactor per stream that lives for the whole execution (a secret
    /// split over two chunks is still masked), then one note; a file tool goes through the
    /// journal; the first call that can change files outside the journal arms the untracked
    /// watch.
    pub(super) async fn execute(&self, call: &ToolCall) -> ToolOutput {
        let resolved = self.resolved();
        let Some(tool) = resolved.registry.get(&call.name) else {
            return ToolOutput::error(format!("There is no tool named {}.", call.name));
        };
        let arguments = match parse_arguments(&call.arguments) {
            Ok(arguments) => arguments,
            Err(text) => return ToolOutput::error(text),
        };
        let call_id = call.id.clone();
        // The whole output stays in the call's result and spill file. A runaway command cannot
        // flood the replay ring and push the run's approval cards and usage out of it.
        let streamed = std::sync::atomic::AtomicUsize::new(0);
        let emit_delta = |stream: OutputStream, text: String| {
            if text.is_empty() {
                return;
            }
            let before = streamed.fetch_add(text.len(), std::sync::atomic::Ordering::Relaxed);
            let text = match live_output_share(before, text) {
                Some(text) => text,
                None => return,
            };
            self.run.emit(AgentEvent::ToolOutputDelta {
                call_id: call_id.clone(),
                stream,
                text,
            });
        };
        let stream_needles = self.redaction_needles().await;
        let lanes = Mutex::new((
            StreamRedactor::default(),
            StreamRedactor::default(),
            stream_needles,
            false,
        ));
        let output = |stream: OutputStream, text: &str| {
            let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let (stdout_lane, stderr_lane, needles, warned) = &mut *lanes;
            let Some(needles) = needles.as_deref() else {
                if !text.is_empty() && !*warned {
                    *warned = true;
                    emit_delta(
                        stream,
                        crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE.to_owned(),
                    );
                }
                return;
            };
            let lane = match stream {
                OutputStream::Stdout => stdout_lane,
                OutputStream::Stderr => stderr_lane,
            };
            emit_delta(stream, lane.push(text, needles));
        };
        let events = |event: ToolEvent| match event {
            ToolEvent::FileChanged {
                path,
                kind,
                added,
                removed,
            } => {
                self.run.emit(AgentEvent::FileChanged {
                    call_id: call_id.clone(),
                    path,
                    change: kind,
                    added,
                    removed,
                    change_id: None,
                });
            }
            ToolEvent::Notice(text) => {
                self.run.emit(AgentEvent::notice(text));
            }
        };
        let ctx = self.context(&resolved, &call.id, Some(&output), Some(&events));
        self.run
            .update(|summary| summary.last_step = Some(call.name.clone()));
        if changes_files_unjournaled(tool.spec()) {
            self.untracked.arm(resolved.workspace.as_deref()).await;
        }
        let result = if journals(&call.name) {
            let (output, events) = apply_journaled(&ctx, &call.name, arguments).await;
            for event in events {
                self.run.emit(event);
            }
            output
        } else {
            tool.call(&ctx, arguments).await
        };
        // The unfinished last line of each stream was held back so a secret split over two
        // chunks is still masked; the call is over, release it.
        {
            let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let (stdout_lane, stderr_lane, needles, _) = &mut *lanes;
            if let Some(needles) = needles.as_deref() {
                emit_delta(OutputStream::Stdout, stdout_lane.finish(needles));
                emit_delta(OutputStream::Stderr, stderr_lane.finish(needles));
            }
        }
        result
    }

    /// Step 5: masks known secrets in a result; when the secret store cannot be read, a result
    /// with any content is replaced by a withhold notice (`true`).
    pub(super) async fn redact_parts(&self, parts: Vec<HubPart>) -> (Vec<HubPart>, bool) {
        let Some(needles) = self.redaction_needles().await else {
            let has_non_empty = parts.iter().any(|part| match part {
                HubPart::Text {
                    text, citations, ..
                } => !text.is_empty() || !citations.is_empty(),
                _ => true,
            });
            if !has_non_empty {
                return (parts, false);
            }
            return (
                vec![HubPart::text(
                    crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE,
                )],
                true,
            );
        };
        (
            parts
                .into_iter()
                .map(|part| match part {
                    HubPart::Text {
                        text,
                        signature,
                        origin,
                        citations,
                    } => HubPart::Text {
                        text: redact_secrets(&text, &needles),
                        signature,
                        origin,
                        citations,
                    },
                    other => other,
                })
                .collect(),
            false,
        )
    }

    /// Step 6: keeps the full output of `call_id`, redacted again with the secrets known now, on
    /// disk for `read_output` and names it on the audit row; `None` when nothing could be kept.
    pub(super) async fn spill(&self, call_id: &str, text: String) -> Option<u64> {
        let root = self.tool_output_dir.clone()?;
        let busy: Vec<String> = self
            .state
            .agent
            .runs
            .active_runs()
            .iter()
            .map(|run| run.summary().session_id)
            .collect();
        let (state, cache, session, call) = (
            self.state.clone(),
            Arc::clone(&self.expanded_needles_cache),
            self.session.id.clone(),
            call_id.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            let needles = load_expanded_needles(&state, &cache)?;
            let redacted = redact_secrets(&text, &needles);
            let written =
                write_spill(&root, &session, &call, &redacted, SpillCaps::DEFAULT, &busy).ok()?;
            // Persist `spill_ref` on the tool-call audit row so watermark-pruned handles also
            // resolve in `agent_tool_output_read` (`read_output`).
            let _ = state
                .db()
                .write(|tx| agent::set_tool_call_spill_ref(tx, &session, &call, &call));
            Some(written)
        })
        .await
        .ok()
        .flatten()
    }
}
