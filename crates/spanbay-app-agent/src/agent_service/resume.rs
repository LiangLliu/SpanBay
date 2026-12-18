//! Resuming a run the app's restart (or quit) interrupted.
//!
//! An interrupted run is judged at startup (`spanbay_agent::agent::recovery`): resumable, or not
//! with a reason. Resuming is always the user's choice ([`agent_run_resume`], or answering one of
//! the gates the run kept, [`agent_gate_answer`]); a new message in the chat, an edit or a retry
//! dismisses it instead ([`dismiss_session`]). A resumed run is a new run of the same chat that
//! goes on from the stored history: it takes up the interrupted run's counters (steps, per-tool
//! allowances, spend, cap passes), its steers and the answers given on its kept gates, and first
//! decides each call the interrupted run left with a placeholder result
//! (`spanbay_agent::agent::resume::decide`): a call that may have taken effect is never run
//! again on its own. A `task` sub-agent is resumed in its own chat through its parent's call; a
//! board node through its board.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use spanbay_agent::agent::approvals::ApprovalAnswer;
use spanbay_agent::agent::dto::AgentRunStarted;
use spanbay_agent::agent::gate::{GateAnswer, PlanDecision};
use spanbay_agent::agent::registry::{ActiveRun, CostDecision, SteerMessage};
use spanbay_agent::agent::resume::{
    JournalEntry, PendingCall, PendingChild, RESTART_UNKNOWN_DECIDER, ResumeAction, ResumeIntro,
    call_digest, decide,
};
use spanbay_agent::agent::runner::ToolCall;
use spanbay_agent::agent::tools::ask_user;
use spanbay_app_state::AppState;
use spanbay_base::cancel::CancelToken;
use spanbay_base::error::AppError;
use spanbay_llm::llm::hub::{HubPart, text_of};
use spanbay_model::agent::board::ChangedFileKind;
use spanbay_model::agent::resume::{
    PendingGate, PendingGateKind, PendingGateStatus, ReplayClass, ResumeState, RunCounters,
    UnresumableReason,
};
use spanbay_model::agent::{
    AgentQuestionAnswer, AgentRole, AgentRunKind, AgentRunStatus, AgentRunSummary, ApprovalScope,
    FileChangeKind, HumanGateBody, HumanGateDto, QueuedContent, ToolCallStatus,
};
use spanbay_model::settings::ToolApproval;
use spanbay_store::{DbConnection, agent, write};

use super::host::{HostResume, blocking};
use super::lifecycle::{Begun, Launch, Resume, last_text_in, run_to_end};
use super::plan::{ApprovedPlan, approved_mode, approved_text, launch_approved_plan};
use super::run::{finish, initial_summary, queued_context_parts};
use super::sessions::{ensure_model_usable, load_session};
use super::subagent::{stored_child_end, stored_origin_line};
use crate::agent_tools::subagent::{ChildEnd, ChildReport, REPORT_CAP_BYTES};

/// An answer to a gate kept from before the restart, as stored (`agent_pending_gates.answer`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RestoredAnswer {
    /// An approval answered once (a kept card offers no lasting scope).
    Approval(ApprovalAnswer),
    /// An `ask_user` question.
    Question(AgentQuestionAnswer),
    /// A plan approved: leaves Plan mode, starts its board when it has one, and starts the
    /// execution run.
    PlanApprove {
        mode: Option<ToolApproval>,
        text: Option<String>,
    },
    /// A plan sent back with the user's additions.
    PlanRevise { text: String },
    /// A plan rejected: dismisses the interrupted plan run and leaves Plan mode.
    PlanReject,
    /// A cost or token pause: go on, or stop the run.
    Cost { proceed: bool },
}

impl RestoredAnswer {
    const fn kind(&self) -> PendingGateKind {
        match self {
            Self::Approval(_) => PendingGateKind::Approval,
            Self::Question(_) => PendingGateKind::Question,
            Self::PlanApprove { .. } | Self::PlanRevise { .. } | Self::PlanReject => {
                PendingGateKind::Plan
            }
            Self::Cost { .. } => PendingGateKind::Cost,
        }
    }

    /// The answer the resumed run's gate takes; `None` for plan approve/reject which resolve
    /// directly without resuming the interrupted run.
    fn into_gate_answer(self) -> Option<GateAnswer> {
        match self {
            Self::Approval(answer) => Some(GateAnswer::Approval(answer)),
            Self::Question(answer) => Some(GateAnswer::Question(answer)),
            Self::PlanRevise { text } => Some(GateAnswer::Plan {
                decision: PlanDecision::Revise,
                mode: None,
                text,
            }),
            Self::Cost { proceed } => Some(GateAnswer::Cost(if proceed {
                CostDecision::Continue
            } else {
                CostDecision::Stop
            })),
            Self::PlanApprove { .. } | Self::PlanReject => None,
        }
    }
}

/// The gates kept from before the last restart that still wait in chat `session_id` (all chats
/// when `None`), oldest first.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be read.
pub fn agent_gates_restored(
    state: &AppState,
    session_id: Option<&str>,
) -> Result<Vec<PendingGate>, AppError> {
    Ok(agent::restored_gates(&*state.db().conn()?, session_id)?)
}

/// Resumes the interrupted top-level run `run_id`: a new run of its chat goes on from where it
/// stopped. Returns as soon as the run is registered; it reports through the chat's stream.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown run; [`AppError::Conflict`] when it cannot be resumed
/// (resumed or dismissed already, unresumable, a sub-agent's or board's run) or the chat is
/// answering; [`AppError::Validation`] when the chat has no usable model.
pub async fn agent_run_resume(state: &AppState, run_id: &str) -> Result<AgentRunStarted, AppError> {
    let id = run_id.to_owned();
    let begun = blocking(state, move |state| begin_resume(state, &id)).await??;
    let started = AgentRunStarted {
        run_id: begun.run.run_id.clone(),
        session_id: begun.session.id.clone(),
        user_message_id: String::new(),
    };
    refresh(state).await;
    let (watched, run, driven) = (state.clone(), Arc::clone(&begun.run), state.clone());
    let task = tokio::spawn(async move {
        run_to_end(&driven, begun, Launch::Main).await;
    });
    tokio::spawn(async move {
        if task.await.is_err() {
            let error = AppError::internal("the run stopped unexpectedly");
            finish(&watched, &run, Err(error)).await;
        }
    });
    Ok(started)
}

/// The user chose not to resume the interrupted run `run_id`: its steers go to the chat's queue
/// and its kept gates are deleted. Returns whether it was resumable.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub async fn agent_run_dismiss(state: &AppState, run_id: &str) -> Result<bool, AppError> {
    let id = run_id.to_owned();
    let dismissed = blocking(state, move |state| -> Result<bool, AppError> {
        let store = state.db().conn()?;
        Ok(write(&store, |tx| dismiss(tx, &id))?)
    })
    .await??;
    refresh(state).await;
    Ok(dismissed)
}

/// Dismisses every resumable `task` sub-agent under `run_id` and every ancestor in its resume
/// chain, deleting their kept gates; returns how many child runs changed.
pub(super) fn dismiss_chain_children(
    tx: &spanbay_store::Tx<'_>,
    run_id: &str,
) -> Result<usize, spanbay_store::StorageError> {
    let mut dismissed = 0;
    for ancestor in agent::resume_chain_run_ids(tx, run_id)? {
        dismissed += agent::dismiss_child_runs(tx, &ancestor)?;
    }
    Ok(dismissed)
}

/// Dismisses run `run_id` in `tx` when it is resumable; whether it was.
fn dismiss(tx: &spanbay_store::Tx<'_>, run_id: &str) -> Result<bool, spanbay_store::StorageError> {
    if !agent::switch_resume_state(
        tx,
        run_id,
        ResumeState::Resumable,
        ResumeState::Dismissed,
        None,
    )? {
        return Ok(false);
    }
    agent::release_steers(tx, run_id)?;
    agent::close_run_gates(tx, run_id)?;
    dismiss_chain_children(tx, run_id)?;
    Ok(true)
}

/// A new turn in chat `session_id` (a message, an edit, a retry) dismisses its resumable run and
/// deletes the gates it kept: the user went on instead. Blocking.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub(super) fn dismiss_session(state: &AppState, session_id: &str) -> Result<(), AppError> {
    let store = state.db().conn()?;
    let changed = write(&store, |tx| -> Result<bool, spanbay_store::StorageError> {
        let mut changed = agent::supersede_session_gates(tx, session_id)? > 0;
        if let Some(run) = agent::resumable_run_of_session(tx, session_id, AgentRunKind::Main)? {
            changed |= dismiss(tx, &run.run_id)?;
        }
        Ok(changed)
    })?;
    if changed {
        state.agent.refresh_restored_gates(&store);
    }
    Ok(())
}

/// What the blocking gate-answer step decided to do next asynchronously.
enum AnswerStep {
    /// The gate was already answered or gone.
    Stale,
    /// Answered/dismissed in place; only refresh the attention snapshot.
    Done,
    /// Resume top-level run `run_id`.
    Resume(String),
    /// Launch an approved plan; re-open `gate` if the launch fails.
    LaunchPlan(Box<(PendingGate, ApprovedPlan)>),
    /// Exit Plan mode after rejecting a kept plan gate.
    ExitPlan(String),
}

/// Answers gate `gate_id` that run `run_id` kept from before the restart, and resumes the run
/// that waited on it (a sub-agent's: its parent chain's current top-level run, which carries the
/// sub-agent on); stopping at a kept cost pause or rejecting a kept plan dismisses the run
/// instead; approving a kept plan leaves Plan mode and starts execution (with its board, if any).
/// The answer reaches only that exact `(run_id, gate_id)`, only while it is open. Returns `false`
/// when the gate no longer waits.
///
/// # Errors
/// [`AppError::Validation`] for an answer the gate does not take (another kind, a lasting scope,
/// an empty plan revision, a question answer the card lacks); [`AppError::Conflict`] or the errors
/// of [`agent_run_resume`] when the run cannot be resumed.
pub async fn agent_gate_answer(
    state: &AppState,
    run_id: &str,
    gate_id: &str,
    answer: RestoredAnswer,
) -> Result<bool, AppError> {
    let (run, gate) = (run_id.to_owned(), gate_id.to_owned());
    let stored = answer.clone();
    let step = blocking(state, move |state| -> Result<AnswerStep, AppError> {
        let store = state.db().conn()?;
        let Some(open) = agent::get_pending_gate(&store, &run, &gate)?
            .filter(|open| open.status == PendingGateStatus::Open)
        else {
            return Ok(AnswerStep::Stale);
        };
        check_answer(&open, &stored)?;
        let value =
            serde_json::to_value(&stored).map_err(|error| AppError::internal(error.to_string()))?;
        match &stored {
            RestoredAnswer::PlanApprove { mode, text } => {
                if !state.agent.plan_active(&open.session_id) {
                    return Err(AppError::conflict("this chat is not in Plan mode"));
                }
                if state
                    .agent
                    .runs
                    .active_for_session(&open.session_id)
                    .is_some()
                {
                    return Err(AppError::conflict("this chat is already answering"));
                }
                let session = load_session(state, &open.session_id)?;
                ensure_model_usable(state, session.target.as_ref())?;
                let board = serde_json::from_value::<HumanGateDto>(open.payload.clone())
                    .ok()
                    .and_then(|card| match card.body {
                        HumanGateBody::Plan { board, .. } => board,
                        _ => None,
                    });
                let claimed = write(&store, |tx| -> Result<bool, spanbay_store::StorageError> {
                    if !agent::answer_pending_gate(tx, &run, &gate, PendingGateKind::Plan, &value)?
                    {
                        return Ok(false);
                    }
                    agent::close_pending_gate(tx, &run, &gate)?;
                    Ok(true)
                })?;
                if !claimed {
                    return Ok(AnswerStep::Stale);
                }
                let previous = session.permission_mode;
                Ok(AnswerStep::LaunchPlan(Box::new((
                    open,
                    ApprovedPlan {
                        session_id: session.id,
                        previous,
                        next: approved_mode(previous, *mode),
                        text: approved_text(text.clone()),
                        board,
                        skills: Vec::new(),
                        contexts: Vec::new(),
                    },
                ))))
            }
            RestoredAnswer::PlanReject => {
                let claimed = write(&store, |tx| -> Result<bool, spanbay_store::StorageError> {
                    if !agent::answer_pending_gate(tx, &run, &gate, PendingGateKind::Plan, &value)?
                    {
                        return Ok(false);
                    }
                    agent::close_pending_gate(tx, &run, &gate)?;
                    dismiss(tx, &run)?;
                    Ok(true)
                })?;
                if !claimed {
                    return Ok(AnswerStep::Stale);
                }
                Ok(AnswerStep::ExitPlan(open.session_id))
            }
            RestoredAnswer::Cost { proceed: false } => {
                let target = top_level_run(&store, &run)?;
                let claimed = write(&store, |tx| -> Result<bool, spanbay_store::StorageError> {
                    if !agent::answer_pending_gate(tx, &run, &gate, open.kind, &value)? {
                        return Ok(false);
                    }
                    agent::close_pending_gate(tx, &run, &gate)?;
                    dismiss(tx, &run)?;
                    if let Some(top) = target.as_deref().filter(|top| *top != run) {
                        dismiss(tx, top)?;
                    }
                    Ok(true)
                })?;
                if !claimed {
                    return Ok(AnswerStep::Stale);
                }
                Ok(AnswerStep::Done)
            }
            _ => {
                // Validate the target top-level run before mutating the gate so an orphaned gate
                // never transitions to answered only to fail resume.
                let target = top_level_run(&store, &run)?;
                if !write(&store, |tx| {
                    agent::answer_pending_gate(tx, &run, &gate, open.kind, &value)
                })? {
                    return Ok(AnswerStep::Stale);
                }
                // Under a board the answer waits for the board's resume, which carries the node on.
                Ok(match target {
                    Some(top) => AnswerStep::Resume(top),
                    None => AnswerStep::Done,
                })
            }
        }
    })
    .await??;
    match step {
        AnswerStep::Stale => Ok(false),
        AnswerStep::Done => {
            refresh(state).await;
            Ok(true)
        }
        AnswerStep::ExitPlan(session_id) => {
            super::plan::agent_plan_set(state, &session_id, false).await?;
            refresh(state).await;
            Ok(true)
        }
        AnswerStep::LaunchPlan(boxed) => {
            let (gate, plan) = *boxed;
            let launched = launch_approved_plan(state, plan).await;
            if let Err(error) = launched {
                // Re-open the kept plan gate so a transient start failure does not discard it.
                let _ = blocking(state, move |state| {
                    state.db().write(|tx| agent::open_pending_gate(tx, &gate))
                })
                .await;
                refresh(state).await;
                return Err(error);
            }
            refresh(state).await;
            Ok(true)
        }
        AnswerStep::Resume(top) => {
            if let Err(error) = agent_run_resume(state, &top).await {
                // If a concurrent `agent_run_resume` claimed `top` right after our answer
                // committed, that atomic `take_run_gates` already consumed our answer.
                let id = top.clone();
                let consumed_by_concurrent_resume = blocking(state, move |state| {
                    let store = state.db().conn()?;
                    let resumed = agent::get_agent_run(&store, &id)?
                        .and_then(|run| run.resume)
                        .is_some_and(|resume| resume.state == ResumeState::Resumed);
                    Ok::<_, AppError>(resumed)
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false);
                refresh(state).await;
                if !consumed_by_concurrent_resume {
                    return Err(error);
                }
            }
            Ok(true)
        }
    }
}

/// Whether `answer` fits the kept gate `gate`.
fn check_answer(gate: &PendingGate, answer: &RestoredAnswer) -> Result<(), AppError> {
    if answer.kind() != gate.kind {
        return Err(AppError::validation(
            "this answer is for another kind of gate",
        ));
    }
    match answer {
        RestoredAnswer::Approval(approval) if approval.scope != ApprovalScope::Once => Err(
            AppError::validation("a kept approval is answered for this call only"),
        ),
        RestoredAnswer::Question(question) => {
            let card: HumanGateDto = serde_json::from_value(gate.payload.clone())
                .map_err(|error| AppError::internal(error.to_string()))?;
            ask_user::check_answer(&card, question)
        }
        RestoredAnswer::PlanRevise { text } if text.trim().is_empty() => {
            Err(AppError::validation("enter what should change in the plan"))
        }
        _ => Ok(()),
    }
}

/// The resumable top-level run of run `run_id`'s tree (itself, or its parent chain's current
/// resumable run for a sub-agent) when it is a chat's own run; `None` under a board, which the
/// user resumes as a whole.
///
/// # Errors
/// [`AppError::Conflict`] when the owning main run cannot be resumed.
fn top_level_run(store: &DbConnection, run_id: &str) -> Result<Option<String>, AppError> {
    let run = agent::get_agent_run(store, run_id)?
        .ok_or_else(|| AppError::not_found(format!("run {run_id} not found")))?;
    let top = match (run.kind, run.parent_run_id.clone()) {
        (AgentRunKind::Subagent, Some(parent)) => agent::get_agent_run(store, &parent)?
            .ok_or_else(|| AppError::not_found(format!("run {parent} not found")))?,
        _ => run,
    };
    if top.kind != AgentRunKind::Main {
        return Ok(None);
    }
    match top.resume.as_ref().map(|resume| resume.state) {
        Some(ResumeState::Resumable) => Ok(Some(top.run_id)),
        // The parent was already resumed once before and interrupted again before taking up this
        // sub-agent: route the answer to the chain's current resumable main run.
        Some(ResumeState::Resumed) => {
            if let Some(tip) =
                agent::resumable_run_of_session(store, &top.session_id, AgentRunKind::Main)?
                && agent::resume_chain_run_ids(store, &tip.run_id)?
                    .iter()
                    .any(|id| id == &top.run_id)
            {
                return Ok(Some(tip.run_id));
            }
            Err(AppError::conflict("this run cannot be resumed"))
        }
        _ => Err(AppError::conflict("this run cannot be resumed")),
    }
}

/// Publishes the kept gates again after a change.
async fn refresh(state: &AppState) {
    let _ = blocking(state, |state| {
        if let Ok(store) = state.db().conn() {
            state.agent.refresh_restored_gates(&store);
        }
    })
    .await;
}

/// Registers the run that resumes top-level run `old_id` and takes up what it left. Blocking.
fn begin_resume(state: &AppState, old_id: &str) -> Result<Begun, AppError> {
    let old = agent::get_agent_run(&*state.db().conn()?, old_id)?
        .ok_or_else(|| AppError::not_found(format!("run {old_id} not found")))?;
    if old.kind != AgentRunKind::Main {
        return Err(AppError::conflict(
            "a sub-agent or board run is resumed through its parent or its board",
        ));
    }
    let session = load_session(state, &old.session_id)?;
    ensure_model_usable(state, session.target.as_ref())?;
    let target = session
        .target
        .clone()
        .ok_or_else(super::sessions::no_model)?;
    let run = ActiveRun::new(
        initial_summary(&old.session_id, AgentRunKind::Main, &target),
        CancelToken::new(),
    );
    let resume = take_up(state, &old, &run)?;
    Ok(Begun {
        run,
        session,
        user: None,
        title: None,
        resume: Some(resume),
    })
}

/// Outcome of the atomic claim transaction in [`take_up`].
enum Claim {
    AlreadyTaken,
    OutOfSteps,
    Taken(Box<Claimed>),
}

struct Claimed {
    next: RunCounters,
    gates: Vec<PendingGate>,
    raw: RawIntro,
    steers: Vec<agent::StoredSteer>,
}

/// Takes interrupted run `old` up into the new run `run` (not registered yet): in one write
/// transaction claims `old` (once), reads and deletes its live gates (so concurrent answers are
/// never lost), captures its chain's pending calls and prior unknown-call audit rows, stores
/// `run`'s row, moves `old`'s steers and drops trailing partials. Then seeds `run`, finishes any
/// ended child's facts outside the DB connection, and hands `run` its steers. On any failure
/// nothing is taken. Blocking.
///
/// # Errors
/// [`AppError::Conflict`] when `old` is not resumable or its chat is answering;
/// [`AppError::Database`] when the store fails.
pub(super) fn take_up(
    state: &AppState,
    old: &AgentRunSummary,
    run: &Arc<ActiveRun>,
) -> Result<Resume, AppError> {
    if old.resume.as_ref().map(|resume| resume.state) != Some(ResumeState::Resumable) {
        return Err(AppError::conflict("this run cannot be resumed"));
    }
    let max_steps = state.settings().ai.agent.max_tool_iterations;
    state.agent.runs.register(run)?;
    let claimed = state.db().write(|tx| -> Result<Claim, AppError> {
        let (counters, _) = agent::run_counters(tx, &old.run_id)?
            .ok_or_else(|| AppError::not_found(format!("run {} not found", old.run_id)))?;
        let steps_before = counters.steps_before.saturating_add(old.iterations);
        if run.kind == AgentRunKind::Main && steps_before >= max_steps {
            if agent::switch_resume_state(
                tx,
                &old.run_id,
                ResumeState::Resumable,
                ResumeState::Unresumable,
                Some(UnresumableReason::Steps.as_str()),
            )? {
                agent::close_run_gates(tx, &old.run_id)?;
                dismiss_chain_children(tx, &old.run_id)?;
            }
            return Ok(Claim::OutOfSteps);
        }
        if !agent::switch_resume_state(
            tx,
            &old.run_id,
            ResumeState::Resumable,
            ResumeState::Resumed,
            None,
        )? {
            return Ok(Claim::AlreadyTaken);
        }
        let next = RunCounters {
            steps_before,
            resumes: counters.resumes.saturating_add(1),
            ..counters
        };
        let chain = agent::resume_chain_run_ids(tx, &old.run_id)?;
        // Atomic with the CAS above: every answer committed before this transaction is seen and
        // consumed, and any concurrent answer waits until the rows are gone and returns stale.
        let gates = agent::take_run_gates(tx, &old.run_id)?;
        let raw = read_raw_intro(tx, old, &chain, &gates)?;
        agent::insert_agent_run(tx, &run.summary())?;
        if let Some(task_id) = run.board_node() {
            agent::set_run_board_task(tx, &run.run_id, &task_id)?;
        }
        agent::resume_from(tx, &run.run_id, &old.run_id, &next)?;
        agent::move_steers(tx, &old.run_id, &run.run_id)?;
        for ancestor in &chain {
            agent::drop_trailing_partials(tx, &old.session_id, ancestor)?;
        }
        let steers = agent::list_steers(tx, &run.run_id)?;
        Ok(Claim::Taken(Box::new(Claimed {
            next,
            gates,
            raw,
            steers,
        })))
    });
    let Claimed {
        next,
        gates,
        raw,
        steers,
    } = match claimed {
        Ok(Claim::Taken(claimed)) => *claimed,
        Ok(Claim::OutOfSteps) => {
            state.agent.runs.discard(&run.run_id);
            return Err(AppError::conflict(
                "the run used all its steps; send a message to go on",
            ));
        }
        Ok(Claim::AlreadyTaken) => {
            state.agent.runs.discard(&run.run_id);
            return Err(AppError::conflict(
                "this run was resumed or dismissed already",
            ));
        }
        Err(error) => {
            state.agent.runs.discard(&run.run_id);
            return Err(error);
        }
    };
    run.seed(&next);
    let (intro, unknown) = finish_intro(state, raw);
    let mut host = HostResume {
        answers: HashMap::new(),
        unknown,
    };
    for gate in gates {
        if gate.status != PendingGateStatus::Answered {
            continue;
        }
        let Some(answer) = gate
            .answer
            .and_then(|value| serde_json::from_value::<RestoredAnswer>(value).ok())
            .and_then(RestoredAnswer::into_gate_answer)
        else {
            continue;
        };
        let digest = (!gate.card_digest.is_empty()).then_some(gate.card_digest);
        // Every gate (including cost pauses: `cost:<currency|tokens>:<cap>`) binds to its exact
        // gate id so an answer for one cap or call never applies to another.
        host.answers.insert(gate.gate_id, (answer, digest));
    }
    for steer in steers {
        let message = steer_message(state, &old.session_id, steer.id, steer.content);
        if let Err(message) = run.try_push_steer(message)
            && let Some(id) = &message.stored_id
        {
            let _ = super::run::forget_steer(state, id);
        }
    }
    Ok(Resume { intro, host })
}

/// A stored steer as the run takes it, its mentions read now (a mention that cannot be read any
/// more is left out rather than losing the message).
fn steer_message(
    state: &AppState,
    session_id: &str,
    stored_id: String,
    content: QueuedContent,
) -> SteerMessage {
    let (context_parts, context_meta) = queued_context_parts(state, session_id, &content)
        .unwrap_or_else(|error| {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.resume",
                &format!("a resumed steer's mentions could not be read: {error}"),
            );
            (Vec::new(), Vec::new())
        });
    SteerMessage {
        parts: content.parts,
        context_parts,
        context_meta,
        contexts: content.contexts,
        skills: content.skills,
        board_mode: content.board_mode,
        stored_id: Some(stored_id),
    }
}

/// Store-only facts gathered inside `take_up`'s transaction before facts/vault reads run outside.
struct RawIntro {
    /// Digests of calls already settled as `Unknown` by an earlier resume in this chain (from
    /// typed audit rows, so repeat protection survives even when no placeholder remains).
    prior_unknown: HashSet<String>,
    pending_turn: Option<RawPendingTurn>,
}

struct RawPendingTurn {
    assistant_id: String,
    tool_message_id: String,
    calls: Vec<RawPendingCall>,
}

struct RawPendingCall {
    call: ToolCall,
    started: bool,
    replay: Option<ReplayClass>,
    gate: Option<PendingGateStatus>,
    journal: Vec<JournalEntry>,
    child: Option<RawChild>,
}

enum RawChild {
    Resumable {
        session_id: String,
    },
    Finished {
        run: Box<AgentRunSummary>,
        text: String,
    },
}

/// Gathers typed unknown-call audit evidence and any remaining placeholder calls across `chain`
/// inside `store` (never touches the secret store).
fn read_raw_intro(
    store: &DbConnection,
    old: &AgentRunSummary,
    chain: &[String],
    gates: &[PendingGate],
) -> Result<RawIntro, AppError> {
    // Rebuild repeat-ask protection from typed audit rows across the entire resume chain so
    // R1 -> R2 -> R3 keeps protecting a settled unknown call even when R3 has no pending intro.
    let mut prior_unknown = HashSet::new();
    for audit in agent::list_run_tool_calls(store, chain)? {
        if audit.decided_by.as_deref() == Some(RESTART_UNKNOWN_DECIDER) {
            prior_unknown.insert(call_digest(&audit.name, &audit.args_json));
        }
    }

    let messages = agent::list_agent_messages(store, &old.session_id)?;
    let Some(tool_at) = messages.iter().rposition(|message| {
        message.role == AgentRole::Tool
            && message
                .run_id
                .as_deref()
                .is_some_and(|id| chain.iter().any(|ancestor| ancestor == id))
    }) else {
        return Ok(RawIntro {
            prior_unknown,
            pending_turn: None,
        });
    };
    let Some(assistant) = messages[..tool_at]
        .iter()
        .rev()
        .find(|message| message.role == AgentRole::Assistant)
    else {
        return Ok(RawIntro {
            prior_unknown,
            pending_turn: None,
        });
    };
    let tool = &messages[tool_at];
    let waiting: Vec<&str> = tool
        .parts
        .iter()
        .filter_map(|part| match part {
            HubPart::ToolResult {
                call_id,
                content,
                is_error: true,
                ..
            } if text_of(content) == agent::PENDING_RESULT_TEXT => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    if waiting.is_empty() {
        return Ok(RawIntro {
            prior_unknown,
            pending_turn: None,
        });
    }
    let starts: HashMap<String, agent::CallStart> =
        agent::call_starts(store, &old.session_id, &waiting)?
            .into_iter()
            .collect();
    let changes = agent::list_runs_file_changes(store, &old.session_id, chain)?;
    let mut calls = Vec::new();
    for part in &assistant.parts {
        let HubPart::ToolCall {
            id,
            name,
            arguments,
            ..
        } = part
        else {
            continue;
        };
        if !waiting.contains(&id.as_str()) {
            continue;
        }
        let call = ToolCall {
            id: id.clone(),
            name: name.clone(),
            arguments: arguments.clone(),
        };
        let start = starts.get(id);
        let child = if name == "task" {
            match agent::child_run_of_call(store, chain, id)? {
                Some(child_run)
                    if child_run.status == AgentRunStatus::Interrupted
                        && child_run
                            .resume
                            .as_ref()
                            .is_some_and(|r| r.state == ResumeState::Resumable) =>
                {
                    Some(RawChild::Resumable {
                        session_id: child_run.session_id,
                    })
                }
                Some(child_run) => {
                    let text = last_text_in(store, &child_run.session_id)?;
                    Some(RawChild::Finished {
                        run: Box::new(child_run),
                        text,
                    })
                }
                None => None,
            }
        } else {
            None
        };
        let journal = changes
            .iter()
            .filter(|change| change.call_id == *id)
            .map(|change| {
                let kind = match change.kind {
                    FileChangeKind::Create => ChangedFileKind::Create,
                    FileChangeKind::Edit if change.after_sha256.is_none() => {
                        ChangedFileKind::Delete
                    }
                    FileChangeKind::Edit => ChangedFileKind::Edit,
                };
                JournalEntry {
                    path: change.path.clone(),
                    kind,
                    added: change.added,
                    removed: change.removed,
                }
            })
            .collect();
        calls.push(RawPendingCall {
            started: start.is_some_and(|start| start.started),
            replay: start.and_then(|start| start.replay),
            gate: gates
                .iter()
                .find(|gate| gate.call_id.as_deref() == Some(id.as_str()))
                .map(|gate| gate.status),
            journal,
            child,
            call,
        });
    }
    Ok(RawIntro {
        prior_unknown,
        pending_turn: Some(RawPendingTurn {
            assistant_id: assistant.id.clone(),
            tool_message_id: tool.id.clone(),
            calls,
        }),
    })
}

/// Finishes [`RawIntro`] outside the DB transaction (safe to collect redacted facts for any
/// finished sub-agent) and returns the decided [`ResumeIntro`] and full unknown-call digest set.
fn finish_intro(state: &AppState, raw: RawIntro) -> (Option<ResumeIntro>, HashSet<String>) {
    let mut unknown = raw.prior_unknown;
    let Some(turn) = raw.pending_turn else {
        return (None, unknown);
    };
    let mut decided = Vec::with_capacity(turn.calls.len());
    for item in turn.calls {
        let child = item.child.map(|child| match child {
            RawChild::Resumable { session_id } => PendingChild::Resumable { session_id },
            RawChild::Finished { run, text } => {
                let end = stored_child_end(&run);
                let facts =
                    super::node_facts::collect_run_facts(state, &run.session_id, &run.run_id, None);
                let origin = stored_origin_line(&run);
                let output = ChildReport {
                    end: end.clone(),
                    text,
                    origin,
                    session_id: Some(run.session_id),
                    facts,
                }
                .into_output();
                let status = if matches!(end, ChildEnd::Cancelled) {
                    ToolCallStatus::Cancelled
                } else if !output.is_error {
                    ToolCallStatus::Ok
                } else if run.status == AgentRunStatus::Interrupted {
                    ToolCallStatus::Interrupted
                } else {
                    ToolCallStatus::Error
                };
                PendingChild::Finished {
                    status,
                    text: text_of(&output.parts),
                    external: output.external,
                    cap: Some(REPORT_CAP_BYTES),
                }
            }
        });
        let pending = PendingCall {
            call: item.call,
            started: item.started,
            replay: item.replay,
            gate: item.gate,
            journal: item.journal,
            child,
        };
        let action = decide(&pending);
        if matches!(action, ResumeAction::Unknown) {
            unknown.insert(call_digest(&pending.call.name, &pending.call.arguments));
        }
        decided.push((pending.call, action));
    }
    (
        Some(ResumeIntro {
            assistant_id: turn.assistant_id,
            tool_message_id: turn.tool_message_id,
            calls: decided,
        }),
        unknown,
    )
}
