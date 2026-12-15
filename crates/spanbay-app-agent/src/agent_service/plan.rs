//! Plan (read-only) mode of a chat.
//!
//! Switch a chat into Plan, answer whether it is, and approve the plan. In
//! Plan only Read and SpanBay-read tools, `read_skill`, `read_attachment`, `todo_write` and
//! `submit_plan` are offered (the rest are absent from the tool list and `blocked` when called
//! anyway: `app::agent_service::resolve`, `host::plan_call`). The model hands its plan over with
//! `submit_plan`, which waits on a `Plan` gate. Approving answers that gate (the run ends
//! `Completed`), leaves Plan, sets the chosen mode, replaces the chat's run board with the plan's
//! draft when it has one (D-396; any other answer keeps the old board) and starts the run that
//! carries the plan out with the user's localised text. Plan is stored on the chat
//! (`agent_sessions.plan_mode`) and survives a relaunch; a sub-agent never inherits it.

use spanbay_agent::agent::dto::{AgentRunInput, AgentRunStarted, ContextRef};
use spanbay_agent::agent::gate::{GateAnswer, GateKind, GatePayload, PlanDecision};
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_model::agent::board::BoardDraft;
use spanbay_model::agent::resume::PendingGateKind;
use spanbay_model::agent::{AgentRunStatus, AgentSessionPatch, HumanGateBody, HumanGateDto};
use spanbay_model::settings::ToolApproval;
use spanbay_store::agent;

use super::board_controls::agent_board_pause;
use super::board_scheduler::replace_and_start;
use super::host::blocking;
use super::run::{agent_run_start, dispatch_next};
use super::sessions::{agent_session_update, ensure_model_usable, load_session};

/// The first message of the run after Approve plan when the caller sent no text (the app sends
/// its localised `chat.plan_approved_text`).
const PLAN_APPROVED_TEXT: &str = "The plan is approved. Carry it out.";
/// What the run after an approved plan with a board reads: the board does the work.
const BOARD_STARTED_TEXT: &str = "[Run board] The approved plan's run board is running: its nodes run as separate sub-agents and their results appear on the board. Do not do the nodes yourself; reply in one or two sentences that the board is running.";

/// Puts the chat in or out of Plan mode, stores it, and returns the mode now. Takes effect at
/// the next step boundary of a run in progress.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat; [`AppError::Database`] when it cannot be stored.
pub async fn agent_plan_set(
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
/// approval and the plan as edited; [`PLAN_APPROVED_TEXT`] when empty) plus the composer's
/// `skills` and `contexts`. A start that fails puts the chat back in Plan with its mode.
///
/// # Errors
/// [`AppError::Conflict`] when the chat is not in Plan, or a run is still writing the plan; the
/// errors of [`agent_run_start`] otherwise.
pub async fn agent_plan_approve(
    state: &AppState,
    session_id: &str,
    text: Option<String>,
    mode: Option<ToolApproval>,
    skills: Vec<String>,
    contexts: Vec<ContextRef>,
) -> Result<AgentRunStarted, AppError> {
    let id = session_id.to_owned();
    // Refused before the waiting plan run is answered and ended.
    let session = blocking(state, move |state| {
        let session = load_session(state, &id)?;
        ensure_model_usable(state, session.target.as_ref()).map(|()| session)
    })
    .await??;
    if !state.agent.plan_active(session_id) {
        return Err(AppError::conflict("this chat is not in Plan mode"));
    }
    let waiting = state.agent.runs.active_for_session(session_id).map(|run| {
        let gate = state.agent.gates.open_gate(&run.run_id, GateKind::Plan);
        (run, gate)
    });
    let previous = session.permission_mode;
    let next = approved_mode(previous, mode);
    let text = approved_text(text);
    let mut approved_board: Option<BoardDraft> = None;
    match waiting {
        Some((_, None)) => return Err(AppError::conflict("wait for the plan to be written first")),
        Some((run, Some(gate_id))) => {
            if let Some(GatePayload::Plan(dto)) =
                state.agent.gates.open_payload(&run.run_id, &gate_id)
                && let HumanGateBody::Plan { board, .. } = dto.body
            {
                approved_board = board;
            }
            // Before the answer: the plan run's end must not start the queue in our place.
            run.hand_over();
            let answer = GateAnswer::Plan {
                decision: PlanDecision::Approve,
                mode: Some(next),
                text: text.clone(),
            };
            if !state.agent.gates.deliver(&run.run_id, &gate_id, answer) {
                run.take_back();
                // The run may have completed meanwhile without starting its queue; a failed or
                // stopped run never starts it (as `finish`).
                if run.status() == AgentRunStatus::Completed {
                    dispatch_next(state, session_id).await;
                }
                return Err(AppError::conflict("the plan no longer waits for approval"));
            }
            run.ended().await;
        }
        // A plan kept from before the restart: approving it carries out its board too.
        None => {
            let id = session_id.to_owned();
            approved_board = blocking(state, move |state| take_kept_plan(state, &id)).await??;
        }
    }
    launch_approved_plan(
        state,
        ApprovedPlan {
            session_id: session_id.to_owned(),
            previous,
            next,
            text,
            board: approved_board,
            skills,
            contexts,
        },
    )
    .await
}

/// Everything needed to leave Plan mode and launch the run that carries an approved plan out.
pub(super) struct ApprovedPlan {
    pub session_id: String,
    pub previous: ToolApproval,
    pub next: ToolApproval,
    pub text: String,
    pub board: Option<BoardDraft>,
    pub skills: Vec<String>,
    pub contexts: Vec<ContextRef>,
}

/// The permission mode an execution run starts in after approving a plan (Full access returns as
/// Approve reads when no mode is picked explicitly).
pub(super) fn approved_mode(previous: ToolApproval, chosen: Option<ToolApproval>) -> ToolApproval {
    chosen.unwrap_or(match previous {
        ToolApproval::AutoAll => ToolApproval::AutoReadOnly,
        other => other,
    })
}

/// The user message carrying an approved plan out, falling back to [`PLAN_APPROVED_TEXT`].
pub(super) fn approved_text(text: Option<String>) -> String {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| PLAN_APPROVED_TEXT.to_owned())
}

/// Leaves Plan mode, switches to `plan.next`, starts `plan.board` if present, and launches the
/// execution run; restores Plan mode and `plan.previous` on failure.
pub(super) async fn launch_approved_plan(
    state: &AppState,
    plan: ApprovedPlan,
) -> Result<AgentRunStarted, AppError> {
    let mut board_started = false;
    let started = async {
        if plan.next != plan.previous {
            set_mode(state, &plan.session_id, plan.next).await?;
        }
        store_plan(state, &plan.session_id, false).await?;
        let launch_text = match plan.board {
            None => plan.text,
            Some(draft) => {
                replace_and_start(state, &plan.session_id, draft).await?;
                board_started = true;
                format!("{}\n\n{BOARD_STARTED_TEXT}", plan.text)
            }
        };
        agent_run_start(
            state,
            AgentRunInput {
                session_id: plan.session_id.clone(),
                text: launch_text,
                skills: plan.skills,
                contexts: plan.contexts,
                // The run that carries the plan out keeps the composer's board switch.
                board_mode: state.agent.board_mode(&plan.session_id),
                ..AgentRunInput::default()
            },
        )
        .await
    }
    .await;
    if let Err(error) = &started {
        let mode = (plan.next != plan.previous).then_some(plan.previous);
        restore(state, &plan.session_id, mode, board_started, error).await;
    }
    started
}

/// The board of the plan gate chat `session_id` kept from before the restart, if one waits; the
/// gate is deleted (the approval is its answer). Blocking.
fn take_kept_plan(state: &AppState, session_id: &str) -> Result<Option<BoardDraft>, AppError> {
    let store = state.db().conn()?;
    let Some(gate) = agent::restored_gates(&store, Some(session_id))?
        .into_iter()
        .rfind(|gate| gate.kind == PendingGateKind::Plan)
    else {
        return Ok(None);
    };
    spanbay_store::write(&store, |tx| {
        agent::close_pending_gate(tx, &gate.run_id, &gate.gate_id)
    })?;
    let board = serde_json::from_value::<HumanGateDto>(gate.payload)
        .ok()
        .and_then(|card| match card.body {
            HumanGateBody::Plan { board, .. } => board,
            _ => None,
        });
    Ok(board)
}

/// Puts a chat whose approved plan could not be carried out back in Plan with the mode it had,
/// pauses the board the plan started (it waits for Resume) and lets the queue the plan held go on.
async fn restore(
    state: &AppState,
    session_id: &str,
    mode: Option<ToolApproval>,
    board_started: bool,
    error: &AppError,
) {
    let note = |what: &str, failure: &AppError| {
        log_line(
            LogLevel::Error,
            "agent.plan",
            &format!("approved plan of {session_id} did not start ({error}); {what}: {failure}"),
        );
    };
    if board_started && let Err(failure) = agent_board_pause(state, session_id).await {
        note("could not pause its board", &failure);
    }
    if let Err(failure) = store_plan(state, session_id, true).await {
        note("could not return to Plan", &failure);
    }
    if let Some(mode) = mode
        && let Err(failure) = set_mode(state, session_id, mode).await
    {
        note("could not restore the mode", &failure);
    }
    dispatch_next(state, session_id).await;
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
        agent_session_update(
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
