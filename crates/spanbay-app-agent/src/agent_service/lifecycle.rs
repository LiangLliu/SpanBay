//! The one lifecycle of every run kind: a top-level run, a `task` sub-agent and a board node.
//!
//! A run is created and stored first ([`Begun`]; a child run through [`begin_child`]), then
//! [`run_to_end`] drives it: the loop runs on a task of its own (a panic inside it still ends the
//! run, as failed), then the run ends. A child run's end is ordered:
//!
//! 1. the processes its chat left running are killed, before the run counts as ended, so
//!    whoever waits for the end (a board node draining, a parent going on) never overlaps them;
//! 2. the run ends ([`finish`]: row, terminal event, registry);
//! 3. the watcher of its events goes (after the terminal event);
//! 4. the chat's in-memory caches (read-before-write hashes, context state) are dropped.
//!
//! The caller then reads what the child left ([`last_text`]). A top-level run keeps its chat's
//! processes and caches: the chat goes on.

use std::sync::Arc;

use spanbay_agent::agent::registry::ActiveRun;
use spanbay_agent::agent::resume::ResumeIntro;
use spanbay_agent::agent::runner::run_agent;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::hub::{HubPart, text_of};
use spanbay_model::agent::{
    AgentEvent, AgentMessage, AgentRole, AgentRunKind, AgentRunResult, AgentRunStatus,
    AgentSession, AgentStopReason, AgentTarget, SubagentRole,
};
use spanbay_model::events::{EventSink, Sequenced};
use spanbay_store::{DbConnection, agent};

use super::host::{HostResume, blocking, new_message, persist_run, store_user_message};
use super::model_info::resolve_model;
use super::run::{Prepared, cost_caps, finish, initial_summary, prepare};
use super::tools::Role;
use crate::agent_tools::subagent::ChildEnd;

/// What panics inside a top-level run's loop reads as.
const MAIN_STOPPED: &str = "the run stopped unexpectedly";

/// A run that is registered and stored but has not started.
pub(super) struct Begun {
    pub(super) run: Arc<ActiveRun>,
    pub(super) session: AgentSession,
    /// The user message it answers; `None` for a resumed run, which goes on from the history.
    pub(super) user: Option<AgentMessage>,
    /// The chat's new title, for a top-level run's first message.
    pub(super) title: Option<String>,
    /// What a resumed run does first and knows from before the restart (D-407).
    pub(super) resume: Option<Resume>,
}

/// A resumed run's start: the calls its interrupted run left, decided, and what its host knows.
pub(super) struct Resume {
    pub(super) intro: Option<ResumeIntro>,
    pub(super) host: HostResume,
}

/// How a run is driven.
pub(super) enum Launch {
    /// The chat's own run: it waits for a top-level slot.
    Main,
    /// A child run (`task` or a board node) under its parent's slot.
    Child {
        role: Role,
        /// Sees every event of the child's run until it ends.
        watcher: Option<Arc<dyn EventSink<Sequenced<AgentEvent>>>>,
        /// What a panic inside the loop reads as.
        stopped: &'static str,
    },
}

/// A child run to create in its stored chat.
pub(super) struct ChildStart {
    /// The child chat, already stored.
    pub(super) session: AgentSession,
    /// The chat was made for this run (it is not a resumed one).
    pub(super) created: bool,
    pub(super) target: AgentTarget,
    /// The `task` call that starts it.
    pub(super) parent_call_id: Option<String>,
    /// The base role its model runs as.
    pub(super) role: Option<SubagentRole>,
    /// The board node it runs.
    pub(super) board_task: Option<String>,
    /// Its brief: the chat's next user message; `None` for a sub-agent resumed after a restart,
    /// which goes on from its history.
    pub(super) parts: Option<Vec<HubPart>>,
    /// When the chat was made or taken up.
    pub(super) now: i64,
    /// A resumed sub-agent's start (`parts` is then `None`).
    pub(super) resume: Option<Resume>,
}

/// Registers the child run `start` describes under `parent` and stores its brief. When that
/// fails the run is discarded and a chat made for it goes with the next purge instead of
/// lingering unseen. Blocking.
///
/// # Errors
/// The registry's or the store's error.
pub(super) fn begin_child(
    state: &AppState,
    parent: &ActiveRun,
    start: ChildStart,
) -> Result<Begun, AppError> {
    let ChildStart {
        session,
        created,
        target,
        parent_call_id,
        role,
        board_task,
        parts,
        now,
        resume,
    } = start;
    let mut summary = initial_summary(&session.id, AgentRunKind::Subagent, &target);
    summary.parent_run_id = Some(parent.run_id.clone());
    summary.parent_call_id = parent_call_id;
    summary.role = role;
    let run = ActiveRun::new(summary, parent.cancel.child());
    if parent.is_suspending() {
        run.suspend();
    }
    if let Some(task_id) = &board_task {
        run.mark_board_node(task_id);
    }
    let started = state.agent.runs.register(&run).and_then(|()| {
        // The run row first, with the connection released before the message takes it again.
        let stored = state
            .db()
            .write(|tx| -> Result<(), AppError> {
                agent::insert_agent_run(tx, &run.summary())?;
                if let Some(task_id) = &board_task {
                    agent::set_run_board_task(tx, &run.run_id, task_id)?;
                }
                Ok(())
            })
            .and_then(|()| {
                parts
                    .map(|parts| {
                        let user =
                            new_message(&session.id, Some(&run.run_id), AgentRole::User, parts);
                        store_user_message(state, &user)
                    })
                    .transpose()
            });
        if stored.is_err() {
            state.agent.runs.discard(&run.run_id);
        }
        stored
    });
    match started {
        Ok(user) => Ok(Begun {
            run,
            session,
            user,
            title: None,
            resume,
        }),
        Err(error) => {
            if created {
                let _ = state
                    .db()
                    .write(|tx| agent::soft_delete_session(tx, &session.id, now));
            }
            Err(error)
        }
    }
}

/// Drives `begun` from its start to its stored end in the order the module describes; returns
/// how it ended, for a child's parent or board node.
pub(super) async fn run_to_end(state: &AppState, begun: Begun, launch: Launch) -> ChildEnd {
    let run = Arc::clone(&begun.run);
    let session_id = begun.session.id.clone();
    let (child_role, watcher, stopped) = match launch {
        Launch::Main => (None, None, MAIN_STOPPED),
        Launch::Child {
            role,
            watcher,
            stopped,
        } => (Some(role), watcher, stopped),
    };
    let child = child_role.is_some();
    let watching = watcher.and_then(|sink| run.hub.subscribe(None, sink).ok());
    // A panic inside the loop (a dependency's) must still end the run.
    let loop_state = state.clone();
    let looped = tokio::spawn(async move { execute(&loop_state, begun, child_role).await }).await;
    let outcome = looped.unwrap_or_else(|_| Err(AppError::internal(stopped)));
    let end = end_of(&outcome);
    if child {
        state.agent.processes.kill_session(&session_id).await;
    }
    finish(state, &run, outcome).await;
    if let Some(id) = watching {
        run.hub.unsubscribe(id);
    }
    if child {
        state.agent.read_hashes.forget_session(&session_id);
        state.agent.runs.forget_context_state(&session_id);
    }
    end
}

/// The run's loop: its start (the events and the row of a running run, the model, the tools and
/// the prompt), the loop itself and the report on files changed outside the journal.
async fn execute(
    state: &AppState,
    mut begun: Begun,
    child_role: Option<Role>,
) -> Result<AgentRunResult, AppError> {
    let resume = begun.resume.take();
    let begun = &begun;
    let prepared = match child_role {
        None => start_main(state, begun, resume).await?,
        Some(role) => start_child(state, begun, role, resume).await?,
    };
    let run = &begun.run;
    if !prepared.connecting.is_empty() {
        run.emit(AgentEvent::McpConnecting {
            server_names: prepared.connecting,
        });
    }
    let outcome = run_agent(
        &state.llm_client().for_session(&begun.session.id),
        &prepared.host,
        &prepared.input,
        &run.cancel,
    )
    .await;
    prepared.host.report_untracked_changes().await;
    outcome
}

/// A top-level run waits `Queued` for a slot, then starts with the chat's queue and title.
async fn start_main(
    state: &AppState,
    begun: &Begun,
    resume: Option<Resume>,
) -> Result<Prepared, AppError> {
    let run = &begun.run;
    let limit = || usize::from(state.settings().ai.agent.max_concurrent_runs);
    let slot = state
        .agent
        .runs
        .acquire_slot(limit, &run.cancel)
        .await
        .ok_or_else(AppError::cancelled)?;
    let target = begun
        .session
        .target
        .as_ref()
        .ok_or_else(super::sessions::no_model)?;
    let model = resolve_model(state, target).await;
    // A cap the model's price cannot reach is said up front.
    let cap_inapplicable = (!cost_caps(&state.settings()).is_empty()
        && matches!(
            &model.price,
            spanbay_llm::llm::usage::PriceResolution::Unknown(_)
        ))
    .then_some(true);
    let summary = run.update(|summary| {
        summary.status = AgentRunStatus::Running;
        summary.cap_inapplicable = cap_inapplicable;
    });
    persist_run(state, summary.clone()).await;
    run.emit(AgentEvent::RunStarted {
        run: Box::new(summary),
    });
    let mut prepared = prepare(
        state,
        run,
        &begun.session,
        Some(slot),
        Role::Main,
        model,
        begun.user.as_ref().map_or(&[], |user| &user.meta.skills),
        resume,
    )
    .await?;
    if let Some(user) = &begun.user {
        run.emit(AgentEvent::UserMessage {
            message: Box::new(user.clone()),
            skills_undelivered: std::mem::take(&mut prepared.skills_undelivered),
        });
    }
    if let Some(title) = &begun.title {
        run.emit(AgentEvent::SessionTitleUpdated {
            session_id: begun.session.id.clone(),
            title: title.clone(),
        });
    }
    run.emit(AgentEvent::QueuedUpdated {
        session_id: begun.session.id.clone(),
        queued: std::mem::take(&mut prepared.queued),
        paused: state.agent.runs.queue_paused(&begun.session.id),
    });
    state.agent.publish_attention();
    Ok(prepared)
}

/// A child run starts at once, without a top-level slot of its own.
async fn start_child(
    state: &AppState,
    begun: &Begun,
    role: Role,
    resume: Option<Resume>,
) -> Result<Prepared, AppError> {
    let run = &begun.run;
    let summary = run.update(|summary| summary.status = AgentRunStatus::Running);
    persist_run(state, summary.clone()).await;
    run.emit(AgentEvent::RunStarted {
        run: Box::new(summary),
    });
    if let Some(user) = &begun.user {
        run.emit(AgentEvent::UserMessage {
            message: Box::new(user.clone()),
            skills_undelivered: Vec::new(),
        });
    }
    state.agent.publish_attention();
    if run.cancel.is_cancelled() {
        return Err(AppError::cancelled());
    }
    let target = begun
        .session
        .target
        .as_ref()
        .ok_or_else(super::sessions::no_model)?;
    let model = resolve_model(state, target).await;
    prepare(
        state,
        run,
        &begun.session,
        None,
        role,
        model,
        begun.user.as_ref().map_or(&[], |user| &user.meta.skills),
        resume,
    )
    .await
}

/// How a run's loop ended, as a child's parent or board node reads it.
fn end_of(outcome: &Result<AgentRunResult, AppError>) -> ChildEnd {
    match outcome {
        Ok(result) => match result.stop_reason {
            // A report cut short by the output cap is still the child's answer.
            AgentStopReason::Completed | AgentStopReason::OutputLimit => ChildEnd::Completed,
            AgentStopReason::ContextFull => ChildEnd::ContextFull,
            AgentStopReason::MaxIterations => ChildEnd::StepLimit,
            AgentStopReason::NoProgress => {
                ChildEnd::Failed("it kept repeating the same call without progress".to_owned())
            }
            AgentStopReason::CostLimit => ChildEnd::CostLimit,
        },
        Err(error) if error.is_cancelled() => ChildEnd::Cancelled,
        Err(error) => ChildEnd::Failed(error.message().to_owned()),
    }
}

/// The child's last assistant message that has text, read on `store`; empty when it wrote none.
pub(super) fn last_text_in(
    store: &DbConnection,
    session_id: &str,
) -> Result<String, spanbay_store::StorageError> {
    let history = agent::list_model_history(store, session_id)?;
    Ok(history
        .iter()
        .rev()
        .filter(|message| message.role == AgentRole::Assistant)
        .map(|message| text_of(&message.parts))
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default())
}

/// The child's last assistant message that has text; empty when it wrote none.
pub(super) async fn last_text(state: &AppState, session_id: &str) -> String {
    let id = session_id.to_owned();
    match blocking(state, move |state| {
        let store = state.db().conn()?;
        last_text_in(&store, &id)
    })
    .await
    {
        Ok(Ok(text)) => text,
        Ok(Err(error)) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.subagent",
                &format!("could not read subagent history for {session_id}: {error}"),
            );
            String::new()
        }
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.subagent",
                &format!("could not run subagent history read for {session_id}: {error}"),
            );
            String::new()
        }
    }
}

/// Counts one active child of its parent run until dropped.
pub(super) struct ActiveChild(pub(super) Arc<ActiveRun>);

impl Drop for ActiveChild {
    fn drop(&mut self) {
        self.0.end_child();
    }
}
