//! Running one `task` sub-agent from creation to its report.
//!
//! Turn a [`ChildRequest`] into a finished child run. The child is a chat of
//! its own (hidden, linked to the parent chat, run and call; it copies the parent's model, folder
//! and permission mode) with a run of kind `Subagent` whose cancellation hangs off the parent's, so
//! stopping the parent, deleting the parent chat or stopping the child alone all end it. It takes
//! no top-level concurrency slot (a parent waiting for its children would hold one). The loop,
//! approvals, cost, persistence and cleanup are the ones of any run ([`run_to_end`]); this module
//! adds the parent's view: `SubagentStarted`, a summary of the child's events (no text deltas),
//! `SubagentFinished`. The child's cost already reaches the parent through the run host
//! (`ServiceHost::record_usage` adds it to the parent run as it is spent).

use std::sync::Arc;

use spanbay_agent::agent::registry::ActiveRun;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_base::time;
use spanbay_llm::llm::hub::{HubImage, HubPart, HubUsage};
use spanbay_model::agent::{
    AgentEvent, AgentModelRole, AgentRunKind, AgentRunStatus, AgentRunSummary, AgentSession,
    AgentTarget, AttachmentKind,
};
use spanbay_model::events::{EventSink, Sequenced};
use spanbay_store::agent;

use super::host::blocking;
use super::lifecycle::{
    ActiveChild, Begun, ChildStart, Launch, begin_child, last_text, run_to_end,
};
use super::node_facts::{UntrackedCollector, collect_facts};
use super::roles::role_target;
use super::run::initial_summary;
use super::sessions::load_session;
use super::tools::Role;
use crate::agent_tools::subagent::{ChildEnd, ChildReport, ChildRequest, SubagentKind, TaskBrief};

/// The model a child with a role runs on: the role, the session target and the model's name
/// form for the report's first line.
struct RoleModel {
    role: AgentModelRole,
    target: AgentTarget,
    label: String,
}

/// The image parts of `ids`, each an image attachment of the chat `session_id` (a vision job may
/// look only at what the user put into this chat).
fn image_parts(
    state: &AppState,
    session_id: &str,
    ids: &[String],
) -> Result<Vec<HubPart>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let attachments = agent::list_session_attachments(&*state.db().conn()?, session_id)?;
    ids.iter()
        .map(|id| {
            let found = attachments
                .iter()
                .find(|attachment| attachment.id == *id)
                .ok_or_else(|| AppError::validation(format!("this chat has no image {id}")))?;
            if found.kind != AttachmentKind::Image || found.removed {
                return Err(AppError::validation(format!(
                    "{} is not an image the sub-agent can see",
                    found.name
                )));
            }
            Ok(HubPart::Image {
                image: HubImage::AttachmentRef {
                    attachment_id: found.id.clone(),
                    media_type: found.media_type.clone(),
                },
                detail: None,
            })
        })
        .collect()
}

/// `micro` millionths of `currency`, to four decimals (`USD 0.0021`).
fn spend_text(currency: &str, micro: i64) -> String {
    let micro = micro.max(0);
    format!(
        "{currency} {}.{:04}",
        micro / 1_000_000,
        (micro % 1_000_000) / 100
    )
}

/// The first line of a role's report: role, model and what the child spent per currency.
fn origin_line(role: &RoleModel, run: &ActiveRun) -> String {
    let spent: Vec<String> = run
        .spend()
        .into_iter()
        .filter(|(_, micro)| *micro > 0)
        .map(|(currency, micro)| spend_text(&currency, micro))
        .collect();
    let mut fields = vec![role.role.as_str().to_owned(), role.label.clone()];
    if !spent.is_empty() {
        fields.push(spent.join(" + "));
    }
    format!("[{}]", fields.join(" · "))
}

/// How a stored child run ended, as its parent's `task` tool reports it when a resumed parent
/// reuses a child that finished before the restart.
pub(super) fn stored_child_end(run: &AgentRunSummary) -> ChildEnd {
    match run.status {
        AgentRunStatus::Completed => match run.stop_reason.as_deref() {
            Some("max_iterations") => ChildEnd::StepLimit,
            Some("context_full") => ChildEnd::ContextFull,
            Some("cost_limit") => ChildEnd::CostLimit,
            Some("no_progress") => {
                ChildEnd::Failed("it kept repeating the same call without progress".to_owned())
            }
            _ => ChildEnd::Completed,
        },
        AgentRunStatus::Cancelled => match run.stop_reason.as_deref() {
            Some("cost_limit") => ChildEnd::CostLimit,
            _ => ChildEnd::Cancelled,
        },
        AgentRunStatus::Failed => ChildEnd::Failed(
            run.error
                .clone()
                .unwrap_or_else(|| "the sub-agent failed".to_owned()),
        ),
        AgentRunStatus::Interrupted
        | AgentRunStatus::Queued
        | AgentRunStatus::Running
        | AgentRunStatus::WaitingApproval => {
            ChildEnd::Failed("the app stopped before the sub-agent finished".to_owned())
        }
    }
}

/// The `[role · model · spend]` first line for a stored child run that ran under a role.
pub(super) fn stored_origin_line(run: &AgentRunSummary) -> Option<String> {
    let role = run.role?;
    let mut fields = vec![role.as_str().to_owned(), run.model_label.clone()];
    if let Some(currency) = run.cost_currency.as_deref()
        && run.cost_micro_usd > 0
    {
        fields.push(spend_text(currency, run.cost_micro_usd));
    }
    Some(format!("[{}]", fields.join(" · ")))
}
/// A new child chat of `source` for a job titled `title`, run by `parent_run_id`: it copies the
/// folder, permission mode, tool, skill and web switches and the SpanBay binding, but not the
/// chat's own instructions (a child sees only its job).
pub(super) fn child_session(
    source: &AgentSession,
    title: &str,
    target: &AgentTarget,
    parent_run_id: &str,
    now: i64,
) -> AgentSession {
    AgentSession {
        id: prefixed_uuid("as"),
        title: title.to_owned(),
        target: Some(target.clone()),
        workspace_dir: source.workspace_dir.clone(),
        permission_mode: source.permission_mode,
        reasoning_effort: source.reasoning_effort,
        disabled_tools: source.disabled_tools.clone(),
        disabled_skills: source.disabled_skills.clone(),
        web_enabled: source.web_enabled,
        title_locked: true,
        pinned_at_ms: None,
        archived_at_ms: None,
        deleted_at_ms: None,
        last_message_id: None,
        parent_session_id: Some(source.id.clone()),
        parent_run_id: Some(parent_run_id.to_owned()),
        todos: Vec::new(),
        total_usage: HubUsage::default(),
        total_cost_micro_usd: 0,
        last_context_tokens: 0,
        spanbay_workspace_id: source.spanbay_workspace_id.clone(),
        spanbay_environment_id: source.spanbay_environment_id.clone(),
        spanbay_workspace_name: None,
        notice: None,
        instructions: None,
        created_at_ms: now,
        updated_at_ms: now,
    }
}

/// The events of a child the parent's subscribers see: tool steps, approvals, file changes, notes,
/// the child's task list and its cost-cap pause. Never a text, reasoning or tool-output delta
/// (the full stream is the child's own), and a tool result without its content.
fn summarize(event: AgentEvent) -> Option<AgentEvent> {
    match event {
        AgentEvent::ToolResult {
            call_id,
            name,
            status,
            duration_ms,
            meta,
            exit_code,
            ..
        } => Some(AgentEvent::ToolResult {
            call_id,
            name,
            status,
            parts: Vec::new(),
            duration_ms,
            meta,
            exit_code,
        }),
        AgentEvent::ToolCallStarted { .. }
        | AgentEvent::ToolApprovalRequired { .. }
        | AgentEvent::ToolApprovalResolved { .. }
        | AgentEvent::FileChanged { .. }
        | AgentEvent::Notice { .. }
        | AgentEvent::TodosUpdated { .. }
        | AgentEvent::CostLimitReached { .. } => Some(event),
        _ => None,
    }
}

/// Forwards the child's summarised events to the parent's stream as `SubagentEvent`s.
fn forwarder(
    parent: Arc<ActiveRun>,
    parent_call_id: String,
    child_run_id: String,
    untracked: Arc<UntrackedCollector>,
) -> Arc<dyn EventSink<Sequenced<AgentEvent>>> {
    Arc::new(move |envelope: Sequenced<AgentEvent>| {
        untracked.observe(&envelope.event);
        if let Some(event) = summarize(envelope.event) {
            parent.emit(AgentEvent::SubagentEvent {
                parent_call_id: parent_call_id.clone(),
                child_run_id: child_run_id.clone(),
                event: Box::new(event),
            });
        }
        true
    })
}

/// Creates (or resumes, when `brief.resume` names a child chat belonging to this parent) the
/// child chat, registers its run under the parent's cancellation and stores the brief as its next
/// user message. Blocking (the store).
fn begin(
    state: &AppState,
    parent: &ActiveRun,
    call_id: &str,
    brief: &TaskBrief,
    role: Option<&RoleModel>,
) -> Result<Begun, AppError> {
    let source = load_session(state, &parent.session_id)?;
    let target = match role {
        Some(role) => role.target.clone(),
        None => source
            .target
            .clone()
            .ok_or_else(|| AppError::validation("choose a model for this chat first"))?,
    };
    let images = image_parts(state, &source.id, &brief.images)?;
    let now = time::now_ms();
    let (session, newly_created) = if let Some(resume_id) = brief.resume.as_deref() {
        let mut existing = load_session(state, resume_id)?;
        if existing.parent_session_id.as_deref() != Some(source.id.as_str())
            || existing.deleted_at_ms.is_some()
        {
            return Err(AppError::not_found(format!(
                "no resumable sub-agent {resume_id} belongs to this chat"
            )));
        }
        if state.agent.runs.active_for_session(&existing.id).is_some() {
            return Err(AppError::conflict(format!(
                "sub-agent {resume_id} is still running"
            )));
        }
        existing.target = Some(target.clone());
        existing.permission_mode = source.permission_mode;
        existing.workspace_dir.clone_from(&source.workspace_dir);
        existing.disabled_tools.clone_from(&source.disabled_tools);
        existing.disabled_skills.clone_from(&source.disabled_skills);
        existing.web_enabled = source.web_enabled;
        existing
            .spanbay_workspace_id
            .clone_from(&source.spanbay_workspace_id);
        existing
            .spanbay_environment_id
            .clone_from(&source.spanbay_environment_id);
        existing.parent_run_id = Some(parent.run_id.clone());
        existing.updated_at_ms = now;
        state
            .db()
            .write(|tx| agent::save_agent_session(tx, &existing))?;
        // A sub-agent the app's restart interrupted goes on from its own history, where it
        // stopped, without a new brief (D-407).
        let interrupted = agent::resumable_run_of_session(
            &*state.db().conn()?,
            &existing.id,
            AgentRunKind::Subagent,
        )?;
        if let Some(old) = interrupted {
            let mut summary = initial_summary(&existing.id, AgentRunKind::Subagent, &target);
            summary.parent_run_id = Some(parent.run_id.clone());
            summary.parent_call_id = Some(call_id.to_owned());
            summary.role = role.map(|role| role.role.base());
            let run = ActiveRun::new(summary, parent.cancel.child());
            if parent.is_suspending() {
                run.suspend();
            }
            let resume = super::resume::take_up(state, &old, &run)?;
            return Ok(Begun {
                run,
                session: existing,
                user: None,
                title: None,
                resume: Some(resume),
            });
        }
        (existing, false)
    } else {
        // A sub-agent sees only its task, not the chat; it gets the user's global instructions
        // from the settings but not the chat's own.
        let session = child_session(&source, &brief.description, &target, &parent.run_id, now);
        state
            .db()
            .write(|tx| agent::save_agent_session(tx, &session))?;
        (session, true)
    };
    begin_child(
        state,
        parent,
        ChildStart {
            session,
            created: newly_created,
            target,
            parent_call_id: Some(call_id.to_owned()),
            // The run row keeps the base role: a `task` child counts as `fast`.
            role: role.map(|role| role.role.base()),
            board_task: None,
            parts: Some(
                std::iter::once(HubPart::text(brief.prompt.clone()))
                    .chain(images)
                    .collect(),
            ),
            now,
            resume: None,
        },
    )
}

/// Runs the child to its end and reports to the parent. Spawned so that it also finishes (row,
/// terminal event, `SubagentFinished`) when the parent's call is abandoned after a stop.
async fn drive(
    state: AppState,
    parent: Arc<ActiveRun>,
    call_id: String,
    kind: SubagentKind,
    begun: Begun,
    role: Option<RoleModel>,
    _child: ActiveChild,
) -> ChildReport {
    let run = Arc::clone(&begun.run);
    parent.emit(AgentEvent::SubagentStarted {
        parent_call_id: call_id.clone(),
        child_run: Box::new(run.summary()),
        child_session_id: begun.session.id.clone(),
    });
    let session_id = begun.session.id.clone();
    let untracked = Arc::new(UntrackedCollector::default());
    let watcher = forwarder(
        Arc::clone(&parent),
        call_id.clone(),
        run.run_id.clone(),
        Arc::clone(&untracked),
    );
    let end = run_to_end(
        &state,
        begun,
        Launch::Child {
            role: Role::Subagent(kind),
            watcher: Some(watcher),
            stopped: "the sub-agent stopped unexpectedly",
        },
    )
    .await;
    parent.emit(AgentEvent::SubagentFinished {
        parent_call_id: call_id,
        child_run: Box::new(run.summary()),
    });
    let text = last_text(&state, &session_id).await;
    let facts = collect_facts(&state, &session_id, &run.run_id, untracked.take()).await;
    ChildReport {
        end,
        text,
        origin: role.as_ref().map(|role| origin_line(role, &run)),
        session_id: Some(session_id),
        facts,
    }
}

/// The interrupted run of sub-agent chat `child` that may be resumed, if any.
pub(crate) async fn interrupted_child(state: &AppState, child: &str) -> Option<String> {
    let child = child.to_owned();
    blocking(state, move |state| {
        agent::resumable_run_of_session(&*state.db().conn().ok()?, &child, AgentRunKind::Subagent)
            .ok()
            .flatten()
            .map(|run| run.run_id)
    })
    .await
    .ok()
    .flatten()
}

/// Runs the sub-agent `request` describes and waits for its report. A child with a role runs on
/// the role's model with the role's agent fallback chain (`ai.agent.fallbacks.<role>`); the role
/// model or one entry of its chain must be callable.
///
/// # Errors
/// The store's error when the child chat or run cannot be created ([`AppError::NotFound`] when the
/// parent chat is gone, [`AppError::Validation`] when it has no model, the role's model cannot be
/// called or an image is not one of the chat's).
pub(crate) async fn run_subagent(
    state: &AppState,
    request: ChildRequest,
) -> Result<ChildReport, AppError> {
    let ChildRequest {
        parent,
        call_id,
        brief,
        role,
    } = request;
    parent.begin_child();
    let child = ActiveChild(Arc::clone(&parent));
    if !parent
        .ensure_slot(
            &state.agent.runs,
            || usize::from(state.settings().ai.agent.max_concurrent_runs),
            &parent.cancel,
        )
        .await
    {
        return Err(AppError::cancelled());
    }
    let role = match role {
        Some(role) => {
            let (target, label) = role_target(state, role).await?;
            Some(RoleModel {
                role,
                target,
                label,
            })
        }
        None => None,
    };
    let (begun, role) = {
        let (parent, call_id, brief) = (Arc::clone(&parent), call_id.clone(), brief.clone());
        blocking(state, move |state| {
            begin(state, &parent, &call_id, &brief, role.as_ref()).map(|begun| (begun, role))
        })
        .await??
    };
    let report = tokio::spawn(drive(
        state.clone(),
        Arc::clone(&parent),
        call_id,
        brief.kind,
        begun,
        role,
        child,
    ))
    .await
    .map_err(|_| AppError::internal("the sub-agent stopped unexpectedly"))?;
    // If the child freed the tree's slot while waiting on an approval/gate and was then cancelled
    // alone (or superseded by a parent steer), the parent must reacquire a slot before continuing.
    if !parent
        .ensure_slot(
            &state.agent.runs,
            || usize::from(state.settings().ai.agent.max_concurrent_runs),
            &parent.cancel,
        )
        .await
    {
        return Err(AppError::cancelled());
    }
    Ok(report)
}
