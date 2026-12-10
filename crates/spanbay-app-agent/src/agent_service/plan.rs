//! Plan (read-only) mode of a chat.
//!
//! Single responsibility: switch a chat into Plan, answer whether it is, and approve the plan. In
//! Plan only Read and SpanBay-read tools, `read_skill`, `read_attachment`, `todo_write` and
//! `submit_plan` are offered (the rest are absent from the tool list and `blocked` when called
//! anyway: `app::agent_service::resolve`, `host::plan_call`). The model hands its plan over with
//! `submit_plan`, which waits on a `Plan` gate. Approving answers that gate (the run ends
//! `Completed`), leaves Plan, sets the chosen mode and starts the run that carries the plan out
//! with the user's localised text. Plan is stored on the chat (`agent_sessions.plan_mode`) and
//! survives a relaunch; a branch or a sub-agent never inherits it.

use spanbay_agent::agent::dto::{AgentRunInput, AgentRunStarted};
use spanbay_agent::agent::gate::{GateAnswer, GateKind, GatePayload, PlanDecision};
use spanbay_agent::agent::model::{AgentSessionPatch, AgentTodoItem, HumanGateBody};
use spanbay_app::app::AppState;
use spanbay_base::error::AppError;
use spanbay_model::settings::ToolApproval;
use spanbay_store::agent;

use super::host::blocking;
use super::run::{agent_run_start_impl, dispatch_next};
use super::sessions::{agent_session_update_impl, load_session};

/// The first message of the run after Approve plan when the caller sent no text.
pub const PLAN_APPROVED_TEXT: &str = "The plan is approved. Carry it out.";

/// Puts the chat in or out of Plan mode, stores it, and returns the mode now. Takes effect at
/// the next step boundary of a run in progress.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat; [`AppError::Database`] when it cannot be stored.
pub async fn agent_plan_set_impl(
    state: &AppState,
    session_id: &str,
    on: bool,
) -> Result<bool, AppError> {
    let id = session_id.to_owned();
    blocking(state, move |state| load_session(state, &id).map(|_| ())).await??;
    store_plan(state, session_id, on).await?;
    Ok(on)
}

/// Approves the plan: answers the run's `Plan` gate when one is open and waits for that run to
/// end, leaves Plan, applies `mode` (none: the mode the chat had, Full access returning as
/// Approve reads) and starts the run that carries the plan out with `text` (the localised
/// approval and the plan as edited; [`PLAN_APPROVED_TEXT`] when empty). A start that fails puts
/// the chat back in Plan with its mode.
///
/// # Errors
/// [`AppError::Conflict`] when the chat is not in Plan, or a run is still writing the plan; the
/// errors of [`agent_run_start_impl`] otherwise.
pub async fn agent_plan_approve_impl(
    state: &AppState,
    session_id: &str,
    text: Option<String>,
    mode: Option<ToolApproval>,
) -> Result<AgentRunStarted, AppError> {
    let id = session_id.to_owned();
    let session = blocking(state, move |state| load_session(state, &id)).await??;
    if !state.agent.plan_active(session_id) {
        return Err(AppError::conflict("this chat is not in Plan mode"));
    }
    let waiting = state.agent.runs.active_for_session(session_id).map(|run| {
        let gate = state.agent.gates.open_gate(&run.run_id, GateKind::Plan);
        (run, gate)
    });
    let previous = session.permission_mode;
    let next = mode.unwrap_or(match previous {
        ToolApproval::AutoAll => ToolApproval::AutoReadOnly,
        other => other,
    });
    let text = text
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| PLAN_APPROVED_TEXT.to_owned());
    let mut approved_tasks: Vec<AgentTodoItem> = Vec::new();
    match waiting {
        Some((_, None)) => return Err(AppError::conflict("wait for the plan to be written first")),
        Some((run, Some(gate_id))) => {
            if let Some(GatePayload::Plan(dto)) =
                state.agent.gates.open_payload(&run.run_id, &gate_id)
                && let HumanGateBody::Plan { tasks, .. } = dto.body
            {
                approved_tasks = tasks;
            }
            run.hand_over();
            let answer = GateAnswer::Plan {
                decision: PlanDecision::Approve,
                mode: Some(next),
                text: text.clone(),
            };
            if !state.agent.gates.deliver(&run.run_id, &gate_id, answer) {
                return Err(AppError::conflict("the plan no longer waits for approval"));
            }
            run.ended().await;
        }
        None => {}
    }
    if next != previous {
        set_mode(state, session_id, next).await?;
    }
    store_plan(state, session_id, false).await?;
    let launch_text = if approved_tasks.is_empty() {
        text
    } else {
        let sid = session_id.to_owned();
        let to_store = approved_tasks.clone();
        blocking(state, move |state| {
            state
                .db()
                .write(|tx| agent::save_session_todos(tx, &sid, &to_store))
                .map_err(AppError::from)
        })
        .await??;
        format!("{text}\n\n{}", format_task_graph_directive(&approved_tasks))
    };
    let started = agent_run_start_impl(
        state,
        AgentRunInput {
            session_id: session_id.to_owned(),
            text: launch_text,
            ..AgentRunInput::default()
        },
    )
    .await;
    if started.is_err() {
        // The chat is back in Plan with the mode it had; the queue the plan held goes on.
        let _ = store_plan(state, session_id, true).await;
        if next != previous {
            let _ = set_mode(state, session_id, previous).await;
        }
        dispatch_next(state, session_id).await;
    }
    started
}

fn format_task_graph_directive(tasks: &[AgentTodoItem]) -> String {
    let mut lines = vec![
        "[Approved Task Graph] Follow the dependencies below (independent branches may run in parallel via `task`), and update `todo_write` as each node transitions to in_progress / completed / failed:".to_owned(),
    ];
    for t in tasks {
        let deps = if t.depends_on.is_empty() {
            "none".to_owned()
        } else {
            t.depends_on.join(", ")
        };
        let group = t
            .group
            .as_deref()
            .map(|g| format!(" · group={g}"))
            .unwrap_or_default();
        lines.push(format!(
            "- `{}` (depends_on: {deps}{group}): {}",
            t.id, t.content
        ));
    }
    lines.join("\n")
}

async fn store_plan(state: &AppState, session_id: &str, on: bool) -> Result<(), AppError> {
    let id = session_id.to_owned();
    blocking(state, move |state| {
        state
            .db()
            .write(|tx| agent::set_session_plan_mode(tx, &id, on))
            .map_err(AppError::from)
    })
    .await??;
    state.agent.set_plan(session_id, on);
    Ok(())
}

async fn set_mode(state: &AppState, session_id: &str, mode: ToolApproval) -> Result<(), AppError> {
    let id = session_id.to_owned();
    blocking(state, move |state| {
        agent_session_update_impl(
            state,
            &id,
            AgentSessionPatch {
                permission_mode: Some(mode),
                ..AgentSessionPatch::default()
            },
        )
        .map(|_| ())
    })
    .await?
}
