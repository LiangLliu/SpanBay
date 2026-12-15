//! The gate step of the per-call pipeline and the run's other waits for the user, over one
//! hold: approvals, cost pauses, and the plans and questions tools open through
//! [`RunControl`].
//!
//! Every wait goes the same way ([`ServiceHost::hold_gate`], [`GateHold`]): the gate is opened
//! (registered before it is announced, so an instant answer is never lost), the wait counts on
//! the tree's root (the top-level slot is free while every branch waits), the run shows as
//! waiting, the card goes out, the answer comes back and is announced; a cancelled wait gives the
//! wait back and republishes attention, otherwise the run waits for its slot again (or, for a
//! plan that ends the run, asks to end) and shows as running. [`RunControl`] is also how tools
//! reach the run board and the run's seen hosts.
//!
//! Every gate is also stored (`agent_pending_gates`, D-409) while it is open, so it outlives a
//! restart and can be answered then; a quit keeps it open. A resumed run's host holds the
//! answers given on kept gates since: the gate the run opens again for the same call takes its
//! answer instead of waiting.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;

use spanbay_agent::agent::approvals::ApprovalOutcome;
use spanbay_agent::agent::attention::PendingApprovalSummary;
use spanbay_agent::agent::gate::{GateAnswer, GateKind, GateOutcome, GatePayload, GateRequest};
use spanbay_agent::agent::registry::{ActiveRun, CostDecision};
use spanbay_agent::agent::resume::call_digest;
use spanbay_agent::agent::runner::{AskInfo, CostPause, RunHost, ToolCall};
use spanbay_agent::agent::tools::{GateWait, RunControl, Vouched};
use spanbay_base::error::AppError;
use spanbay_base::time;
use spanbay_model::agent::approvals::RuleContext;
use spanbay_model::agent::board::{Board, BoardChangePatch, BoardDraft};
use spanbay_model::agent::resume::{PendingGate, PendingGateKind, PendingGateStatus};
use spanbay_model::agent::tools::ToolApprovalPreview;
use spanbay_model::agent::{
    AgentEvent, AgentRunStatus, ApprovalDecision, ApprovalScope, CostShare, GateOutcomeDto,
    HumanGateDto, HumanGateKind,
};
use spanbay_store::agent;

use super::{ServiceHost, blocking, persist_run};

/// Characters of a card's one-line summary.
const SUMMARY_CHARS: usize = 120;

/// The first line of `text`, cut to [`SUMMARY_CHARS`] characters.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > SUMMARY_CHARS {
        let cut: String = line.chars().take(SUMMARY_CHARS).collect();
        format!("{cut}…")
    } else {
        line.to_owned()
    }
}

/// What the board shows of an approval: one plain line, and the whole command, URL or argument
/// text when the call is Low risk (the board offers an inline Allow only then).
fn card_text(call: &ToolCall, ask: &AskInfo) -> (String, Option<String>) {
    let line = match &ask.preview {
        Some(ToolApprovalPreview::Command { cmd, .. }) => format!("Run: {}", first_line(cmd)),
        Some(ToolApprovalPreview::Diff { path, .. }) => format!("Change {path}"),
        Some(ToolApprovalPreview::Url { url }) => format!("{}: {}", call.name, first_line(url)),
        Some(ToolApprovalPreview::Summary { text }) => first_line(text),
        None => format!("{}: {}", call.name, first_line(&call.arguments)),
    };
    let full_text = (ask.risk == "low").then(|| match &ask.preview {
        Some(ToolApprovalPreview::Command { cmd, .. }) => cmd.clone(),
        Some(ToolApprovalPreview::Url { url }) => url.clone(),
        Some(ToolApprovalPreview::Summary { text }) => text.clone(),
        _ => call.arguments.clone(),
    });
    (line, full_text)
}

/// RAII guard for one active human wait on a run tree's root (`begin_wait` / `end_wait`).
/// Ensures `end_wait()` runs exactly once on the same `root` even if the waiting future is
/// dropped early (for example while `set_waiting().await` persists status after cancellation).
struct WaitGuard {
    root: Option<Arc<ActiveRun>>,
}

impl WaitGuard {
    fn begin(root: Arc<ActiveRun>) -> Self {
        root.begin_wait();
        Self { root: Some(root) }
    }

    fn finish(mut self) -> Option<(Arc<ActiveRun>, bool)> {
        let root = self.root.take()?;
        let needs_slot = root.end_wait();
        Some((root, needs_slot))
    }
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        if let Some(root) = self.root.take() {
            let _ = root.end_wait();
        }
    }
}

/// One wait of the run on the user, from [`ServiceHost::hold_gate`] until it is released.
/// Dropping it (the waiting future was abandoned) ends the wait.
pub(super) struct GateHold<'h> {
    host: &'h ServiceHost,
    wait: WaitGuard,
}

impl GateHold<'_> {
    /// The wait ended without an answer to act on (the run was cancelled): the wait goes and
    /// the attention snapshot is published again.
    fn moot(self) {
        drop(self.wait);
        self.host.state.agent.publish_attention();
    }

    /// The run goes on: it waits for a top-level slot again when this branch is the first to
    /// resume, then shows as running at `step`; `false` when it was cancelled meanwhile.
    async fn resume(self, step: &str) -> bool {
        if !self.host.reacquire_slot(self.wait).await {
            return false;
        }
        self.host
            .set_status(AgentRunStatus::Running, Some(step))
            .await;
        true
    }

    /// The run ends after this step: it gives its wait back without queueing for a slot, asks
    /// to end and shows as running at `step` until it does.
    async fn end_run(self, step: &str) {
        drop(self.wait);
        self.host
            .end_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.host
            .set_status(AgentRunStatus::Running, Some(step))
            .await;
    }
}

impl ServiceHost {
    /// Stores the gate `gate_id` the run opens; a failure only loses what a restart would keep.
    async fn store_gate(
        &self,
        gate_id: &str,
        call: Option<(&str, String)>,
        kind: PendingGateKind,
        payload: serde_json::Value,
    ) {
        let (call_id, card_digest) = call.map_or((None, String::new()), |(id, digest)| {
            (Some(id.to_owned()), digest)
        });
        let gate = PendingGate {
            run_id: self.run.run_id.clone(),
            gate_id: gate_id.to_owned(),
            // The chat the user sees: a sub-agent's gate is listed under its parent chat.
            session_id: self.effective_chat_id().to_owned(),
            call_id,
            kind,
            payload,
            card_digest,
            status: PendingGateStatus::Open,
            answer: None,
            opened_ms: time::now_ms(),
            answered_ms: None,
        };
        let stored = blocking(&self.state, move |state| {
            state.db().write(|tx| agent::open_pending_gate(tx, &gate))
        })
        .await;
        if !matches!(stored, Ok(Ok(()))) {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.gate",
                &format!("could not store gate {gate_id}; a restart would lose it"),
            );
        }
    }

    /// Deletes the stored gate `gate_id` once it no longer waits.
    async fn close_gate(&self, gate_id: &str) {
        let (run_id, gate_id) = (self.run.run_id.clone(), gate_id.to_owned());
        let _ = blocking(&self.state, move |state| {
            state
                .db()
                .write(|tx| agent::close_pending_gate(tx, &run_id, &gate_id))
        })
        .await;
    }

    /// Starts a wait on a gate of `kind`: the wait counts on the tree's root, then the run shows
    /// as waiting at `step`.
    async fn hold_gate(&self, kind: GateKind, step: &str) -> GateHold<'_> {
        let hold = GateHold {
            host: self,
            wait: WaitGuard::begin(self.root()),
        };
        self.set_waiting(kind, step).await;
        hold
    }

    /// How long an unwatched gate waits.
    fn gate_timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.approval_timeout_s()))
    }

    /// The run waits on a gate of `kind` (`WaitingApproval` with its `status_detail`).
    async fn set_waiting(&self, kind: GateKind, step: &str) {
        let summary = self.run.update(|summary| {
            summary.status = AgentRunStatus::WaitingApproval;
            summary.status_detail = Some(kind.status_detail().to_owned());
            summary.last_step = Some(step.to_owned());
        });
        persist_run(&self.state, summary).await;
        self.state.agent.publish_attention();
    }

    /// Ends `wait` and waits for a top-level slot again when this branch is the first to resume;
    /// `false` when the run was cancelled meanwhile.
    async fn reacquire_slot(&self, wait: WaitGuard) -> bool {
        let Some((root, needs_slot)) = wait.finish() else {
            return !self.run.cancel.is_cancelled();
        };
        if !needs_slot {
            return !self.run.cancel.is_cancelled();
        }
        root.ensure_slot(
            &self.state.agent.runs,
            || usize::from(self.state.settings().ai.agent.max_concurrent_runs),
            &self.run.cancel,
        )
        .await
    }

    /// Writes the run's currency (that of the calls it booked, never the main model's by
    /// default), awake time and timed-out flag; a failure only loses a marker.
    async fn save_extras(&self) {
        let (run, currency) = (Arc::clone(&self.run), self.run.summary().cost_currency);
        let _ = blocking(&self.state, move |state| {
            state.db().write(|tx| {
                agent::set_agent_run_extras(
                    tx,
                    &run.run_id,
                    currency.as_deref(),
                    run.awake_ms(),
                    run.approval_timed_out(),
                )
            })
        })
        .await;
    }

    /// Step 3 of the pipeline: asks the user about `call` and waits for the answer. An answer the
    /// user gave on this call's kept gate after a restart is the answer, while the call is the
    /// one it asked about.
    pub(super) async fn approval(&self, call: &ToolCall, ask: &AskInfo) -> ApprovalOutcome {
        let digest = call_digest(&call.name, &call.arguments);
        if let Some(GateAnswer::Approval(answer)) = self.take_answer(&call.id, Some(&digest)) {
            return ApprovalOutcome::Answered(answer);
        }
        let runtime = &self.state.agent;
        let (line, full_text) = card_text(call, ask);
        let summary = PendingApprovalSummary {
            run_id: self.run.run_id.clone(),
            session_id: self.session.id.clone(),
            call_id: call.id.clone(),
            tool: call.name.clone(),
            reason: ask.reason.clone(),
            preview: ask.preview.clone(),
            requested_ms: time::now_ms(),
            risk: ask.risk.to_owned(),
            summary: line.clone(),
            full_text: full_text.clone(),
            card: ask.card.as_deref().cloned(),
        };
        let rule_chat_id = self.effective_chat_id();
        let workspace_dir = self
            .resolved()
            .workspace
            .as_deref()
            .map(spanbay_base::platform::normalize_display_path);
        let context = ask.card.as_ref().map_or_else(
            || RuleContext {
                session_id: rule_chat_id.to_owned(),
                workspace_dir: workspace_dir.clone(),
                tool: call.name.clone(),
                pattern: None,
                offered: vec![ApprovalScope::Once],
            },
            |card| card.rule_context(rule_chat_id, workspace_dir.as_deref(), &call.name),
        );
        let stored = serde_json::to_value(&summary).unwrap_or_default();
        // Registered before the card is announced, so an instant answer is never lost.
        let Some(ticket) = runtime.approvals.register(summary, context) else {
            return ApprovalOutcome::Cancelled;
        };
        let hold = self.hold_gate(GateKind::Approval, &call.name).await;
        self.store_gate(
            &call.id,
            Some((&call.id, digest)),
            PendingGateKind::Approval,
            stored,
        )
        .await;
        self.run.emit(AgentEvent::ToolApprovalRequired {
            run_id: self.run.run_id.clone(),
            call_id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
            class: ask.class,
            read_only: ask.read_only,
            destructive: ask.destructive,
            reason: ask.reason.clone(),
            preview: ask.preview.clone(),
            risk: ask.risk.to_owned(),
            summary: line,
            full_text,
            card: ask.card.clone(),
        });
        runtime.publish_attention();
        let outcome = ticket
            .wait(
                &runtime.gate(&self.run),
                &self.run.cancel,
                self.gate_timeout(),
            )
            .await;
        match &outcome {
            ApprovalOutcome::Answered(answer) => {
                self.run.emit(AgentEvent::ToolApprovalResolved {
                    call_id: call.id.clone(),
                    decision: answer.decision,
                    scope: answer.scope,
                    timed_out: false,
                });
            }
            ApprovalOutcome::TimedOut | ApprovalOutcome::Superseded => {
                self.run.emit(AgentEvent::ToolApprovalResolved {
                    call_id: call.id.clone(),
                    decision: ApprovalDecision::Deny,
                    scope: ApprovalScope::Once,
                    timed_out: outcome == ApprovalOutcome::TimedOut,
                });
            }
            ApprovalOutcome::Cancelled => {}
        }
        if !(outcome == ApprovalOutcome::Cancelled && self.run.is_suspending()) {
            self.close_gate(&call.id).await;
        }
        if outcome == ApprovalOutcome::TimedOut {
            self.run.mark_approval_timed_out();
            self.save_extras().await;
        }
        if outcome == ApprovalOutcome::Cancelled {
            hold.moot();
            return ApprovalOutcome::Cancelled;
        }
        if !hold.resume(&call.name).await {
            runtime.publish_attention();
            return ApprovalOutcome::Cancelled;
        }
        outcome
    }

    /// Pauses the run at a cap and waits for the user; `None` when it was cancelled. Nobody
    /// answering in time stops the run at the cap (AI-chatux-14).
    pub(super) async fn cost_gate(&self, pause: &CostPause<'_>) -> Option<CostDecision> {
        let gate_id = format!("cost:{}:{}", pause.currency.unwrap_or("tokens"), pause.cap);
        // The user chose to go on at this exact currency/token cap after a restart.
        if let Some(GateAnswer::Cost(decision)) = self.take_answer(&gate_id, None) {
            return Some(decision);
        }
        let runtime = &self.state.agent;
        let ticket = runtime.gates.open(GateRequest {
            gate_id: gate_id.clone(),
            run_id: self.run.run_id.clone(),
            session_id: self.session.id.clone(),
            kind: GateKind::Cost,
            payload: GatePayload::Cost,
            opened_ms: time::now_ms(),
        })?;
        let hold = self.hold_gate(GateKind::Cost, "cost limit").await;
        self.store_gate(
            &gate_id,
            None,
            PendingGateKind::Cost,
            serde_json::json!({
                "spent": pause.spent,
                "cap": pause.cap,
                "next_cap": pause.next_cap,
                "currency": pause.currency,
            }),
        )
        .await;
        let root = self.root();
        let breakdown: Vec<CostShare> = match pause.currency {
            Some(currency) => root
                .spend_by_part(currency)
                .into_iter()
                .map(|(part, micro)| CostShare {
                    part: part.to_owned(),
                    micro,
                })
                .collect(),
            None => vec![CostShare {
                part: "main".to_owned(),
                micro: pause.spent,
            }],
        };
        let unpriced = root.unpriced_models();
        self.run.emit(AgentEvent::CostLimitReached {
            run_id: self.run.run_id.clone(),
            cost_micro: pause.spent,
            cap_micro: pause.cap,
            currency: pause.currency.unwrap_or_default().to_owned(),
            breakdown: (!breakdown.is_empty()).then_some(breakdown),
            next_cap_micro: Some(pause.next_cap),
            unpriced_models: (!unpriced.is_empty()).then_some(unpriced),
            tokens: pause.currency.is_none().then_some(true),
        });
        let outcome = ticket
            .wait(
                &runtime.gate(&self.run),
                &self.run.cancel,
                self.gate_timeout(),
            )
            .await;
        if !(matches!(outcome, GateOutcome::Cancelled) && self.run.is_suspending()) {
            self.close_gate(&gate_id).await;
        }
        let decision = match outcome {
            GateOutcome::Answered(GateAnswer::Cost(decision)) => decision,
            GateOutcome::TimedOut => CostDecision::Stop,
            _ => {
                hold.moot();
                return None;
            }
        };
        // Losing the slot to a cancel publishes nothing here: the run ends right after.
        hold.resume("model").await.then_some(decision)
    }
}

impl RunControl for ServiceHost {
    fn await_gate(
        &self,
        card: HumanGateDto,
        step: &'static str,
        ends_run: fn(&GateOutcome) -> bool,
    ) -> BoxFuture<'_, GateWait> {
        Box::pin(async move {
            let runtime = &self.state.agent;
            let (kind, payload, stored_kind) = match card.kind {
                HumanGateKind::Plan => (
                    GateKind::Plan,
                    GatePayload::Plan(card.clone()),
                    PendingGateKind::Plan,
                ),
                HumanGateKind::Question => (
                    GateKind::Question,
                    GatePayload::Question(card.clone()),
                    PendingGateKind::Question,
                ),
            };
            let gate_id = card.id.clone();
            // Answered on its kept gate after a restart: the answer is the outcome.
            if let Some(answer) = self.take_answer(&gate_id, None) {
                let outcome = GateOutcome::Answered(answer);
                if ends_run(&outcome) {
                    self.end_requested
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                return GateWait::Ended(outcome);
            }
            let stored = serde_json::to_value(&card).unwrap_or_default();
            let Some(ticket) = runtime.gates.open(GateRequest {
                gate_id: gate_id.clone(),
                run_id: self.run.run_id.clone(),
                session_id: self.session.id.clone(),
                kind,
                opened_ms: card.created_at_ms,
                payload,
            }) else {
                return GateWait::AlreadyOpen;
            };
            let hold = self.hold_gate(kind, step).await;
            // A plan's or a question's gate is its call's.
            self.store_gate(
                &gate_id,
                Some((&gate_id, String::new())),
                stored_kind,
                stored,
            )
            .await;
            self.run.emit(AgentEvent::GateOpened {
                run_id: self.run.run_id.clone(),
                gate: card,
            });
            let outcome = ticket
                .wait(
                    &runtime.gate(&self.run),
                    &self.run.cancel,
                    self.gate_timeout(),
                )
                .await;
            if matches!(outcome, GateOutcome::Cancelled) && self.run.is_suspending() {
                self.mark_call_suspended(&gate_id);
            } else {
                self.close_gate(&gate_id).await;
            }
            let resolved = outcome.dto();
            self.run.emit(AgentEvent::GateResolved {
                run_id: self.run.run_id.clone(),
                gate_id,
                outcome: resolved,
            });
            if resolved == GateOutcomeDto::Moot {
                hold.moot();
                return GateWait::Cancelled;
            }
            if ends_run(&outcome) {
                hold.end_run(step).await;
            } else if !hold.resume(step).await {
                runtime.publish_attention();
                return GateWait::Cancelled;
            }
            GateWait::Ended(outcome)
        })
    }

    fn load_board(&self) -> BoxFuture<'_, Result<Option<Board>, AppError>> {
        Box::pin(async move {
            let sid = self.session.id.clone();
            blocking(&self.state, move |state| {
                agent::load_board(&*state.db().conn()?, &sid).map_err(AppError::from)
            })
            .await?
        })
    }

    fn replace_board(&self, draft: BoardDraft) -> BoxFuture<'_, Result<Board, AppError>> {
        Box::pin(super::super::board_scheduler::replace_and_start(
            &self.state,
            &self.session.id,
            draft,
        ))
    }

    fn change_board(&self, patch: BoardChangePatch) -> BoxFuture<'_, Result<Board, AppError>> {
        Box::pin(super::super::board_scheduler::apply_change(
            &self.state,
            &self.session.id,
            patch,
        ))
    }

    fn vouch(&self, seen: Vouched<'_>) {
        let mut hosts = self
            .seen_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match seen {
            Vouched::Text(text) => hosts.note_text(text),
            Vouched::Url(url) => hosts.note_url(url),
            Vouched::Host(host) => hosts.note_host(host),
        }
    }
}
