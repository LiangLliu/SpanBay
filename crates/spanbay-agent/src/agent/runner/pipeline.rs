//! The per-call pipeline: running the tool calls of one assistant turn.
//!
//! Every call goes through the same steps in this fixed order, and this module is the one place
//! that orders them (the host implements the steps it owns, it never reorders them):
//!
//! 1. Inspect and 2. permission: [`RunHost::plan_call`] classifies the call (registry, Plan mode,
//!    arguments, the tool's own inspection), then applies the board's declared writes, the
//!    outbound and remote-host guards and the permission layers; the audit row goes to
//!    `input-available`.
//! 3. Gate: an `Ask` verdict writes `approval-requested` and waits on
//!    [`RunHost::request_approval`]; an edited call is planned again.
//! 4. Execute: [`RunHost::run_tool`] runs the tool with its live output redacted by a stateful
//!    per-stream redactor that spans the whole execution; a cancel abandons it after
//!    [`CANCEL_GRACE`].
//! 5. Redact: folder data of an untrusted folder has its hidden characters shown, then
//!    [`RunHost::redact`] masks known secrets (an unreadable store withholds the output).
//! 6. Spill: a result over the cap is kept on disk ([`RunHost::spill_output`]) and the model reads
//!    its head with a `read_output` handle; when nothing can be kept, head and tail stay.
//! 7. Envelope: external data and untrusted folder data are wrapped once, here, so later steps
//!    resend the same bytes (R3); the user's approval note goes first and the progress probe,
//!    which saw the text before the envelope, may append a nudge.
//! 8. Persist: [`RunHost::save_tool_result`], or one transaction for a parallel batch.
//! 9. Audit: [`RunHost::record_call`] with the final state.
//! 10. Event: `ToolResult`.
//!
//! Step 4 first marks a call that may change something as started (a restart then tells it from
//! one that never ran, D-408). When the app quits (D-410), a call waiting on the user and the
//! calls not run yet keep their placeholder results and gates for a resume; [`resume_calls`] is a
//! resumed run's first work on them.
//!
//! Calls are planned one by one in call order (a step may change what the next call is allowed);
//! consecutive parallel-safe allowed calls then run concurrently, up to [`MAX_PARALLEL_CALLS`],
//! and their results are stored in call order, so the history is valid after every call. Every
//! call ends with a result part: a run that is cancelled or steered answers the calls it did not
//! run with a status text instead of leaving them pending.

use std::sync::{Mutex, PoisonError};

use spanbay_base::cancel::CancelToken;
use spanbay_base::error::AppError;
use spanbay_base::time::now_ms;
use spanbay_llm::llm::hub::HubPart;
use spanbay_llm::llm::hub::text_of;
use spanbay_model::agent::resume::ReplayClass;
use spanbay_model::agent::{AgentEvent, ApprovalDecision, ToolCallStatus};

use super::super::approvals::{ApprovalAnswer, ApprovalOutcome};
use super::super::context::cap_text_parts;
use super::super::resume::{RESTART_UNKNOWN_DECIDER, ResumeAction, UNKNOWN_RESULT};
use super::super::tool_output_files::{READ_OUTPUT, head_with_marker};
use super::super::tools::{ToolOutput, envelope_parts};
use super::progress::{Observed, ProgressProbe};
use super::{
    AskInfo, CANCEL_GRACE, CallAudit, MAX_PARALLEL_CALLS, RunHost, ToolCall, ToolPlan, Verdict,
    approval_timed_out_text, unrun_text,
};

/// How one call ended, before it is stored.
struct Settled {
    status: ToolCallStatus,
    parts: Vec<HubPart>,
    is_error: bool,
    decided_by: Option<String>,
    decision: Option<&'static str>,
    decided_ms: Option<i64>,
    started_ms: Option<i64>,
    /// The call as it ran (the user may have edited its arguments).
    arguments: String,
    /// The tool's UI link-out, when it has one.
    meta: Option<spanbay_model::agent::tools::ToolResultMeta>,
    /// The result is external data: stored inside an `<external_data>` envelope.
    external: bool,
    /// The user's note on the approval, put before the result once it is cut and wrapped.
    note: Option<String>,
    /// The tool's own, smaller cut for the model ([`ToolOutput::cap`]).
    cap: Option<usize>,
    /// The exit status of the process behind the result ([`ToolOutput::exit_code`]).
    exit_code: Option<i32>,
    /// The app quit while the call waited on the user: it keeps its placeholder and its gate.
    suspended: bool,
}

impl Settled {
    fn text(status: ToolCallStatus, text: impl Into<String>, call: &ToolCall) -> Self {
        Self {
            is_error: !matches!(status, ToolCallStatus::Ok),
            status,
            parts: vec![HubPart::text(text)],
            decided_by: Some("mode".to_owned()),
            decision: None,
            decided_ms: None,
            started_ms: None,
            arguments: call.arguments.clone(),
            meta: None,
            external: false,
            cap: None,
            exit_code: None,
            note: None,
            suspended: false,
        }
    }

    /// A call the app's quit left waiting: nothing is stored for it.
    fn suspended(call: &ToolCall) -> Self {
        Self {
            suspended: true,
            ..Self::text(ToolCallStatus::Expired, String::new(), call)
        }
    }
}

/// The audit state string of a final status (the tool state machine of the UI).
const fn state_of(status: ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Ok => "output-available",
        ToolCallStatus::Error | ToolCallStatus::Interrupted => "output-error",
        ToolCallStatus::Denied | ToolCallStatus::Blocked => "output-denied",
        ToolCallStatus::Cancelled => "output-cancelled",
        ToolCallStatus::ApprovalTimedOut => "approval-timed-out",
        ToolCallStatus::Expired => "approval-expired",
        ToolCallStatus::Superseded => "output-superseded",
    }
}

/// Results that are never kept on disk: a page of kept output, and attachment reads (the
/// original is in the attachment store).
const NO_SPILL: [&str; 2] = [READ_OUTPUT, "read_attachment"];
/// Tools whose results carry the content of the chat's folder (file text, names, command output).
const FOLDER_DATA_TOOLS: [&str; 6] = [
    "read_file",
    "grep",
    "glob",
    "list_dir",
    spanbay_model::agent::tools::SHELL,
    "shell_output",
];

/// `parts` with the hidden characters of their text made visible.
fn sanitized_texts(parts: Vec<HubPart>) -> Vec<HubPart> {
    parts
        .into_iter()
        .map(|part| match part {
            HubPart::Text {
                text,
                signature,
                origin,
                citations,
            } => HubPart::Text {
                text: spanbay_agent_policy::untrusted::sanitize_untrusted(&text).into_owned(),
                signature,
                origin,
                citations,
            },
            other => other,
        })
        .collect()
}

/// How a result was cut for the model.
struct Kept {
    /// Size of the full (redacted) text.
    output_bytes: u64,
    truncated: bool,
    spill_ref: Option<String>,
}

/// Prefixes a user's note to a tool result so the model reads it first.
fn with_note(note: Option<&str>, mut parts: Vec<HubPart>) -> Vec<HubPart> {
    if let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) {
        parts.insert(0, HubPart::text(format!("User note: {note}")));
    }
    parts
}

pub(super) struct CallRun<'a, H> {
    pub host: &'a H,
    pub cancel: &'a CancelToken,
    pub assistant_id: &'a str,
    pub tool_message_id: &'a str,
    pub probe: &'a Mutex<ProgressProbe>,
    /// The cap a window learned from a context-length error puts on one result, below the
    /// host's cap.
    pub learned_cap: Option<usize>,
}

/// Answers `calls` with `text` without running them (the step limit, a call cut off by the output
/// cap).
///
/// # Errors
/// The store's error when a result cannot be saved.
pub(super) async fn refuse_calls<H: RunHost>(
    run: &CallRun<'_, H>,
    calls: &[ToolCall],
    status: ToolCallStatus,
    text: &str,
) -> Result<(), AppError> {
    for call in calls {
        run.finish(call, &unplanned(), Settled::text(status, text, call))
            .await?;
    }
    Ok(())
}

/// The plan of a call that is answered without being classified.
fn unplanned() -> ToolPlan {
    ToolPlan {
        class: spanbay_model::agent::tools::ToolClass::Internal,
        risk: "low",
        parallel_safe: false,
        verdict: Verdict::Run,
        decided_by: None,
    }
}

/// A resumed run's first work (D-407): stores the decided result of each call its interrupted
/// run left with a placeholder, and runs the others through the pipeline, in call order; `true`
/// when the run was cancelled meanwhile.
///
/// # Errors
/// The store's error when a result cannot be saved.
pub(super) async fn resume_calls<H: RunHost>(
    run: &CallRun<'_, H>,
    calls: &[(ToolCall, ResumeAction)],
) -> Result<bool, AppError> {
    let mut index = 0;
    while let Some((call, action)) = calls.get(index) {
        match action {
            ResumeAction::Unknown => {
                let settled = Settled {
                    decided_by: Some(RESTART_UNKNOWN_DECIDER.to_owned()),
                    ..Settled::text(ToolCallStatus::Interrupted, UNKNOWN_RESULT, call)
                };
                run.finish(call, &unplanned(), settled).await?;
                index += 1;
            }
            ResumeAction::Settle {
                status,
                text,
                external,
                cap,
            } => {
                let settled = Settled {
                    decided_by: Some("restart".to_owned()),
                    external: *external,
                    cap: *cap,
                    ..Settled::text(*status, text.clone(), call)
                };
                run.finish(call, &unplanned(), settled).await?;
                index += 1;
            }
            ResumeAction::Run { .. } => {
                let mut batch = Vec::new();
                while let Some((call, ResumeAction::Run { arguments })) = calls.get(index) {
                    batch.push(ToolCall {
                        arguments: arguments.clone(),
                        ..call.clone()
                    });
                    index += 1;
                }
                if execute_calls(run, batch).await? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Runs the calls of one turn; `true` when the run was cancelled meanwhile.
///
/// # Errors
/// The store's error when a result cannot be saved.
pub(super) async fn execute_calls<H: RunHost>(
    run: &CallRun<'_, H>,
    calls: Vec<ToolCall>,
) -> Result<bool, AppError> {
    let (host, cancel) = (run.host, run.cancel);
    let mut index = 0;
    let mut lookahead: Option<(usize, ToolPlan)> = None;
    while index < calls.len() {
        if cancel.is_cancelled() {
            // A quit leaves the calls not run yet with their placeholders, for a resume.
            if !host.suspending() {
                run.finish_unrun(&calls[index..], ToolCallStatus::Cancelled)
                    .await?;
            }
            return Ok(true);
        }
        if host.steer_pending() {
            run.finish_unrun(&calls[index..], ToolCallStatus::Superseded)
                .await?;
            return Ok(false);
        }
        let call = &calls[index];
        let plan = match lookahead.take() {
            Some((at, plan)) if at == index => plan,
            _ => host.plan_call(call).await,
        };
        run.record(call, &plan, "input-available").await;
        if plan.verdict == Verdict::Run && plan.parallel_safe {
            let mut batch = vec![(call, plan)];
            let mut next = index + 1;
            while let Some(candidate) = calls.get(next)
                && host.parallel_safe(&candidate.name)
            {
                let planned = host.plan_call(candidate).await;
                if planned.verdict != Verdict::Run || !planned.parallel_safe {
                    // Preserve the already-computed plan so the next iteration does not plan twice.
                    lookahead = Some((next, planned));
                    break;
                }
                run.record(candidate, &planned, "input-available").await;
                batch.push((candidate, planned));
                next += 1;
            }
            run.run_batch(batch).await?;
            index = next;
        } else {
            let settled = run.settle(call, &plan).await;
            run.finish(call, &plan, settled).await?;
            index += 1;
        }
    }
    Ok(cancel.is_cancelled())
}

impl<H: RunHost> CallRun<'_, H> {
    async fn record(&self, call: &ToolCall, plan: &ToolPlan, state: &'static str) {
        self.host
            .record_call(CallAudit {
                call_id: call.id.clone(),
                name: call.name.clone(),
                class: plan.class,
                state,
                arguments: call.arguments.clone(),
                risk: plan.risk,
                message_id: self.assistant_id.to_owned(),
                decided_by: plan.decided_by.clone(),
                decision: None,
                decided_ms: None,
                started_ms: None,
                ended_ms: None,
                output_bytes: 0,
                truncated: false,
                spill_ref: None,
                exit_code: None,
            })
            .await;
    }

    /// Answers calls that never ran and stores the results.
    async fn finish_unrun(
        &self,
        calls: &[ToolCall],
        status: ToolCallStatus,
    ) -> Result<(), AppError> {
        refuse_calls(self, calls, status, unrun_text(status)).await
    }

    /// Runs a batch of allowed parallel-safe calls with a rolling concurrency window of
    /// [`MAX_PARALLEL_CALLS`] (so fast calls start as soon as any slot frees without head-of-line
    /// wave barriers) and stores the results in original call order.
    async fn run_batch(&self, batch: Vec<(&ToolCall, ToolPlan)>) -> Result<(), AppError> {
        let limit = tokio::sync::Semaphore::new(MAX_PARALLEL_CALLS);
        let settled = futures_util::future::join_all(batch.iter().map(|(call, plan)| {
            let limit = &limit;
            async move {
                let _permit = limit.acquire().await.ok();
                self.settle(call, plan).await
            }
        }))
        .await;
        if batch.len() <= 1 {
            for ((call, plan), settled) in batch.iter().zip(settled) {
                self.finish(call, plan, settled).await?;
            }
            return Ok(());
        }
        let mut prepared = Vec::with_capacity(batch.len());
        let mut result_parts = Vec::with_capacity(batch.len());
        for ((call, plan), settled) in batch.iter().zip(settled) {
            if settled.suspended {
                continue;
            }
            let prepped = self.prepare_finish(call, plan, settled).await;
            result_parts.push(HubPart::ToolResult {
                call_id: call.id.clone(),
                name: Some(call.name.clone()),
                content: prepped.parts.clone(),
                is_error: prepped.is_error,
            });
            prepared.push((call, plan, prepped));
        }
        self.host
            .save_tool_results(self.tool_message_id, result_parts)
            .await?;
        for (call, plan, prepped) in prepared {
            self.publish_finish(call, plan, prepped).await;
        }
        Ok(())
    }

    /// Decides one call: refuse, ask, run.
    async fn settle(&self, call: &ToolCall, plan: &ToolPlan) -> Settled {
        match &plan.verdict {
            // No policy decided a call that could not run, so the audit row names no decider.
            Verdict::Invalid(text) => Settled {
                decided_by: None,
                ..Settled::text(ToolCallStatus::Error, text.clone(), call)
            },
            Verdict::Refuse(reason) => Settled {
                decision: Some("deny"),
                decided_ms: Some(now_ms()),
                decided_by: Some(plan.decided_by.clone().unwrap_or_else(|| "mode".to_owned())),
                ..Settled::text(ToolCallStatus::Blocked, format!("Not run: {reason}."), call)
            },
            Verdict::Run => {
                let mut settled = self.run_now(call, None).await;
                settled.decided_by =
                    Some(plan.decided_by.clone().unwrap_or_else(|| "mode".to_owned()));
                settled.decision = Some("allow");
                settled.decided_ms = settled.started_ms;
                settled
            }
            Verdict::Ask(ask) => self.ask_then_run(call, plan, ask).await,
        }
    }

    async fn ask_then_run(&self, call: &ToolCall, plan: &ToolPlan, ask: &AskInfo) -> Settled {
        self.record(call, plan, "approval-requested").await;
        let outcome = self.host.request_approval(call, ask).await;
        let decided_ms = Some(now_ms());
        let decided = |mut settled: Settled, by: &str, decision: &'static str| {
            settled.decided_by = Some(by.to_owned());
            settled.decision = Some(decision);
            settled.decided_ms = decided_ms;
            settled
        };
        match outcome {
            ApprovalOutcome::Answered(ApprovalAnswer {
                decision: ApprovalDecision::Deny,
                message,
                ..
            }) => {
                let text = match message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                    Some(note) => format!("The user denied this call: {note}"),
                    None => "The user denied this call.".to_owned(),
                };
                decided(
                    Settled::text(ToolCallStatus::Denied, text, call),
                    "user",
                    "deny",
                )
            }
            ApprovalOutcome::Answered(answer) => {
                let mut effective = call.clone();
                if let Some(edited) = answer.edited_arguments {
                    effective.arguments = edited;
                    // The edit is the user's own, already reviewed; only a hard refusal or a
                    // call that cannot run at all stops it.
                    let rechecked = self.host.plan_call(&effective).await;
                    match rechecked.verdict {
                        Verdict::Invalid(text) => {
                            return decided(
                                Settled::text(ToolCallStatus::Error, text, &effective),
                                "user",
                                "allow",
                            );
                        }
                        Verdict::Refuse(reason) => {
                            return decided(
                                Settled::text(
                                    ToolCallStatus::Blocked,
                                    format!("Not run: {reason}."),
                                    &effective,
                                ),
                                rechecked.decided_by.as_deref().unwrap_or("mode"),
                                "deny",
                            );
                        }
                        Verdict::Run | Verdict::Ask(_) => {}
                    }
                }
                let settled = self.run_now(&effective, answer.message.as_deref()).await;
                decided(settled, "user", "allow")
            }
            ApprovalOutcome::TimedOut => decided(
                Settled::text(
                    ToolCallStatus::ApprovalTimedOut,
                    approval_timed_out_text(self.host.approval_timeout_s()),
                    call,
                ),
                "timeout",
                "timeout",
            ),
            ApprovalOutcome::Superseded => Settled::text(
                ToolCallStatus::Superseded,
                unrun_text(ToolCallStatus::Superseded),
                call,
            ),
            ApprovalOutcome::Cancelled if self.host.suspending() => Settled::suspended(call),
            ApprovalOutcome::Cancelled => Settled::text(
                ToolCallStatus::Expired,
                unrun_text(ToolCallStatus::Expired),
                call,
            ),
        }
    }

    /// Executes the tool, abandoning it a short while after a cancel.
    async fn run_now(&self, call: &ToolCall, note: Option<&str>) -> Settled {
        let now = now_ms();
        let started_ms = Some(now);
        let replay = self.host.replay_class(&call.name);
        // Unmarked, a call that may change something would read as never run after a restart
        // and could run twice: fail closed for every replay class that needs a start mark.
        let needs_mark = !matches!(replay, ReplayClass::Pure | ReplayClass::Gate);
        if needs_mark && !self.host.mark_started(call, replay, now).await {
            return Settled::text(
                ToolCallStatus::Error,
                "Not run: the call could not be recorded before it ran.",
                call,
            );
        }
        let run = self.host.run_tool(call);
        tokio::pin!(run);
        let (output, cancelled) = tokio::select! {
            output = &mut run => (output, self.cancel.is_cancelled()),
            () = self.cancel.cancelled() => {
                tokio::select! {
                    output = &mut run => (output, true),
                    () = self.host.clock().sleep(CANCEL_GRACE) => (
                        ToolOutput::error("Cancelled before the tool finished."),
                        true,
                    ),
                }
            }
        };
        // A tool that waited on the user (including a side-effecting tool suspended at its own
        // confirmation gate) or delegated to a child when the app quit keeps its placeholder.
        if cancelled
            && self.host.suspending()
            && (matches!(replay, ReplayClass::Gate | ReplayClass::Delegated)
                || self.host.call_suspended(&call.id))
        {
            return Settled::suspended(call);
        }
        let superseded = !cancelled && self.host.superseded(&call.id);
        let status = if cancelled {
            ToolCallStatus::Cancelled
        } else if superseded {
            ToolCallStatus::Superseded
        } else if output.is_error {
            ToolCallStatus::Error
        } else {
            ToolCallStatus::Ok
        };
        let parts = if superseded {
            vec![HubPart::text(unrun_text(ToolCallStatus::Superseded))]
        } else {
            output.parts
        };
        Settled {
            status,
            is_error: output.is_error || cancelled || superseded,
            parts,
            meta: output.meta,
            external: output.external && !superseded,
            cap: output.cap.filter(|_| !superseded),
            // A cancelled call was killed: whatever status it reports is not an outcome.
            exit_code: output.exit_code.filter(|_| !cancelled && !superseded),
            note: note.filter(|_| !superseded).map(str::to_owned),
            decided_by: None,
            decision: None,
            decided_ms: None,
            started_ms,
            arguments: call.arguments.clone(),
            suspended: false,
        }
    }

    /// Redacts a result and cuts it to the model's cap: a cut result's full text is kept
    /// on disk first and the model sees its start with a `read_output` handle; when nothing can
    /// be kept, head and tail stay as before.
    async fn cap_result(
        &self,
        call: &ToolCall,
        parts: Vec<HubPart>,
        own_cap: Option<usize>,
    ) -> (Vec<HubPart>, Kept, bool) {
        let host_cap = self
            .learned_cap
            .map_or(self.host.result_cap_bytes(), |learned| {
                self.host.result_cap_bytes().min(learned)
            });
        let cap = own_cap.map_or(host_cap, |own| host_cap.min(own));
        let (parts, withheld) = self.host.redact(parts).await;
        let text = text_of(&parts);
        let output_bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
        // Check combined text across all text parts (not just individual parts), so multi-part
        // MCP outputs cannot bypass capping/spilling.
        let over = text.len() > cap;
        if !over {
            let kept = Kept {
                output_bytes,
                truncated: false,
                spill_ref: None,
            };
            return (parts, kept, withheld);
        }
        if !withheld
            && !NO_SPILL.contains(&call.name.as_str())
            && let Some(total) = self.host.spill_output(&call.id, text.clone()).await
        {
            let mut cut = vec![HubPart::text(head_with_marker(&text, cap, &call.id, total))];
            cut.extend(
                parts
                    .into_iter()
                    .filter(|part| !matches!(part, HubPart::Text { .. })),
            );
            let kept = Kept {
                output_bytes,
                truncated: true,
                spill_ref: Some(call.id.clone()),
            };
            return (cut, kept, withheld);
        }
        let kept = Kept {
            output_bytes,
            truncated: true,
            spill_ref: None,
        };
        (cap_text_parts(parts, cap), kept, withheld)
    }

    /// Prepares capped, enveloped, progress-probed tool output before persistence.
    async fn prepare_finish(
        &self,
        call: &ToolCall,
        _plan: &ToolPlan,
        mut settled: Settled,
    ) -> PreparedFinish {
        let ended_ms = now_ms();
        let skip_redact = matches!(
            settled.status,
            ToolCallStatus::Blocked
                | ToolCallStatus::Denied
                | ToolCallStatus::Superseded
                | ToolCallStatus::Expired
                | ToolCallStatus::ApprovalTimedOut
        ) || (settled.status == ToolCallStatus::Cancelled
            && settled.started_ms.is_none());
        // What the file tools and the shell read from a folder the user has not trusted is
        // external data like a web page: its hidden characters are shown before it is cut or
        // kept on disk, so pages read back with `read_output` show them too.
        let folder_data = !settled.external
            && FOLDER_DATA_TOOLS.contains(&call.name.as_str())
            && self.host.folder_untrusted();
        if folder_data {
            settled.parts = sanitized_texts(std::mem::take(&mut settled.parts));
        }
        let (parts, kept, withheld) = if skip_redact {
            let text = text_of(&settled.parts);
            let kept = Kept {
                output_bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
                truncated: false,
                spill_ref: None,
            };
            (settled.parts, kept, false)
        } else {
            self.cap_result(call, settled.parts, settled.cap).await
        };
        if withheld {
            settled.is_error = true;
            if settled.status == ToolCallStatus::Ok {
                settled.status = ToolCallStatus::Error;
            }
            self.host.emit(AgentEvent::notice(format!(
                "Tool `{}` output was withheld because the secret store could not be read for redaction.",
                call.name
            )));
        }
        let observed = text_of(&parts);
        // Wrapped once, here, and stored: later steps resend the same bytes (R3).
        let parts = if folder_data || settled.external {
            envelope_parts(&call.name, parts)
        } else {
            parts
        };
        let mut parts = with_note(settled.note.as_deref(), parts);
        let nudge = self
            .probe
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(&Observed {
                name: &call.name,
                arguments: &settled.arguments,
                status: settled.status,
                denied_by_user: settled.decided_by.as_deref() == Some("user")
                    && settled.decision == Some("deny"),
                result: &observed,
            });
        if let Some(nudge) = nudge {
            parts.push(HubPart::text(nudge.text));
            self.host.emit(AgentEvent::coded_notice(
                "no_progress",
                format!(
                    "The agent seems stuck ({}); it was asked to change approach.",
                    nudge.signal.as_str()
                ),
                &[
                    ("signal", nudge.signal.as_str().to_owned()),
                    ("tool", call.name.clone()),
                ],
            ));
        }
        let duration_ms = settled
            .started_ms
            .map_or(0, |started| u64::try_from(ended_ms - started).unwrap_or(0));
        PreparedFinish {
            parts,
            is_error: settled.is_error,
            status: settled.status,
            arguments: settled.arguments,
            decided_by: settled.decided_by,
            decision: settled.decision,
            decided_ms: settled.decided_ms,
            started_ms: settled.started_ms,
            ended_ms,
            kept,
            exit_code: settled.exit_code,
            meta: settled.meta,
            duration_ms,
        }
    }

    /// Records the audit row and emits `ToolResult` after persistence.
    async fn publish_finish(&self, call: &ToolCall, plan: &ToolPlan, prepped: PreparedFinish) {
        self.host
            .record_call(CallAudit {
                call_id: call.id.clone(),
                name: call.name.clone(),
                class: plan.class,
                state: state_of(prepped.status),
                arguments: prepped.arguments,
                risk: plan.risk,
                message_id: self.assistant_id.to_owned(),
                decided_by: prepped.decided_by,
                decision: prepped.decision,
                decided_ms: prepped.decided_ms,
                started_ms: prepped.started_ms,
                ended_ms: Some(prepped.ended_ms),
                output_bytes: prepped.kept.output_bytes,
                truncated: prepped.kept.truncated,
                spill_ref: prepped.kept.spill_ref,
                exit_code: prepped.exit_code,
            })
            .await;
        self.host.emit(AgentEvent::ToolResult {
            call_id: call.id.clone(),
            name: call.name.clone(),
            status: prepped.status,
            parts: prepped.parts,
            duration_ms: prepped.duration_ms,
            meta: prepped.meta,
            exit_code: prepped.exit_code,
        });
    }

    /// Stores the result of a call and publishes it.
    async fn finish(
        &self,
        call: &ToolCall,
        plan: &ToolPlan,
        settled: Settled,
    ) -> Result<(), AppError> {
        if settled.suspended {
            return Ok(());
        }
        let prepped = self.prepare_finish(call, plan, settled).await;
        self.host
            .save_tool_result(
                self.tool_message_id,
                HubPart::ToolResult {
                    call_id: call.id.clone(),
                    name: Some(call.name.clone()),
                    content: prepped.parts.clone(),
                    is_error: prepped.is_error,
                },
            )
            .await?;
        self.publish_finish(call, plan, prepped).await;
        Ok(())
    }
}

struct PreparedFinish {
    parts: Vec<HubPart>,
    is_error: bool,
    status: ToolCallStatus,
    arguments: String,
    decided_by: Option<String>,
    decision: Option<&'static str>,
    decided_ms: Option<i64>,
    started_ms: Option<i64>,
    ended_ms: i64,
    kept: Kept,
    exit_code: Option<i32>,
    meta: Option<spanbay_model::agent::tools::ToolResultMeta>,
    duration_ms: u64,
}
