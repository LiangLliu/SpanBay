//! Tests of the run loop over a scripted model and an in-memory host: no database, no network, no
//! sleeping (time moves when a test advances the manual clock).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures_util::FutureExt;
use serde_json::json;
use tokio::sync::Barrier;

use spanbay_base::cancel::CancelToken;
use spanbay_base::error::AppError;
use spanbay_llm::llm::capabilities::{Capability, CapabilitySource};
use spanbay_llm::llm::client::{AttemptSummary, ChatError, ChatErrorKind, ChatTarget};
use spanbay_llm::llm::hub::{HubEvent, HubFinish, HubPart, HubRole};
use spanbay_llm::llm::usage::{Price, PriceResolution, PriceSource};
use spanbay_model::agent::tools::{ToolClass, ToolSpec};
use spanbay_model::agent::{
    AgentEvent, AgentRole, AgentRunResult, AgentStopReason, ApprovalDecision, ApprovalScope,
    ReasoningEffort, ToolCallStatus,
};

use super::fakes::{
    Behavior, FakeBackend, FakeHost, ManualClock, Step, Stored, call_turn, context_length_failure,
    finish, says, start, text, text_turn, until, usage,
};
use super::{
    AskInfo, CANCEL_GRACE, CompactionPolicy, CostCap, ModelInfo, RunInput, STALL_TIMEOUT, Verdict,
    approval_timed_out_text, run_agent,
};
use crate::agent::approvals::{ApprovalAnswer, ApprovalOutcome};
use crate::agent::registry::CostDecision;
use crate::agent::resume::{ResumeAction, ResumeIntro, UNKNOWN_RESULT};
use crate::agent::tools::ToolOutput;
use spanbay_model::agent::resume::ReplayClass;

fn input() -> RunInput {
    RunInput {
        target: ChatTarget::Named {
            name: "t".into(),
            fallbacks: Vec::new(),
        },
        model_label: "m".into(),
        system: Some("sys".into()),
        tools: Vec::new(),
        native_web_search: false,
        reasoning: None,
        max_iterations: 20,
        model: ModelInfo::default(),
        compaction: CompactionPolicy {
            auto: false,
            threshold_pct: 85,
            keep_turns: 2,
        },
        cost_caps: Vec::new(),
        wrap_up_last_step: true,
        prompt_cache: None,
        max_run_tokens: None,
        summarizer: None,
        resume: None,
    }
}

/// The default input, for tests that never change it.
fn base() -> &'static RunInput {
    static BASE: std::sync::LazyLock<RunInput> = std::sync::LazyLock::new(input);
    &BASE
}

const READ_ARGS: &str = r#"{"path":"a"}"#;

fn read_host(clock: &Arc<ManualClock>) -> FakeHost {
    FakeHost::new(clock).say(AgentRole::User, "hi").tool(
        "read",
        ToolClass::Read,
        true,
        Verdict::Run,
        says("file body"),
    )
}

fn ask(reason: &str) -> Verdict {
    Verdict::Ask(AskInfo {
        reason: reason.into(),
        class: ToolClass::Exec,
        read_only: false,
        destructive: false,
        preview: None,
        card: None,
        risk: "medium",
    })
}

fn allow() -> ApprovalOutcome {
    ApprovalOutcome::Answered(ApprovalAnswer {
        decision: ApprovalDecision::Allow,
        scope: ApprovalScope::Once,
        message: None,
        edited_arguments: None,
    })
}

/// Runs the loop with a real-time guard: a stuck loop fails the test instead of hanging it.
async fn run(
    backend: &FakeBackend,
    host: &FakeHost,
    input: &RunInput,
) -> Result<AgentRunResult, AppError> {
    run_cancellable(backend, host, input, &CancelToken::new()).await
}

async fn run_cancellable(
    backend: &FakeBackend,
    host: &FakeHost,
    input: &RunInput,
    cancel: &CancelToken,
) -> Result<AgentRunResult, AppError> {
    tokio::time::timeout(
        Duration::from_secs(20),
        run_agent(backend, host, input, cancel),
    )
    .await
    .expect("the run loop is stuck")
}

fn has_event(host: &FakeHost, wanted: impl Fn(&AgentEvent) -> bool) -> bool {
    host.events().iter().any(wanted)
}

fn texts(host: &FakeHost) -> String {
    host.events()
        .iter()
        .filter_map(|event| match event {
            AgentEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn last_request_texts(backend: &FakeBackend) -> Vec<(HubRole, String)> {
    let requests = backend.requests.lock().unwrap();
    requests
        .last()
        .unwrap()
        .messages
        .iter()
        .map(|message| {
            (
                message.role,
                spanbay_llm::llm::hub::text_of(&message.content),
            )
        })
        .collect()
}

#[tokio::test]
async fn text_streaming_partial_saves_usage_timings_and_stop_reasons() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(vec![
            start(),
            Step::Advance(Duration::from_millis(1_500)),
            text("a"),
            Step::Advance(Duration::from_secs(2)),
            text("b"),
            Step::Advance(Duration::from_secs(2)),
            text("c"),
            usage(10, 5),
            finish(HubFinish::Stop),
        ])
        .script(vec![
            start(),
            text("cut"),
            usage(10, 4096),
            finish(HubFinish::Length),
        ]);
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    let mut inp = input();
    inp.reasoning = Some(ReasoningEffort::High);
    inp.native_web_search = true;
    inp.model.context_limit = Some(1_000);
    inp.model
        .capabilities
        .apply(Capability::WebSearch, true, CapabilitySource::Declared);
    inp.tools = vec![ToolSpec {
        name: "read".into(),
        description: "reads".into(),
        input_schema: json!({"type": "object"}),
        read_only: true,
        destructive: false,
        source: spanbay_model::agent::tools::ToolSource::Builtin,
        class: ToolClass::Read,
        parallel_safe: true,
    }];

    let result = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(
        (result.stop_reason, result.iterations, texts(&host).as_str()),
        (AgentStopReason::Completed, 1, "abc")
    );
    assert!(host.state.partial_saves.load(Ordering::SeqCst) >= 1);
    assert_eq!(host.state.attachment_resolutions.load(Ordering::SeqCst), 1);
    assert!(has_event(&host, |e| matches!(
        e,
        AgentEvent::Usage {
            ttft_ms: Some(1_500),
            stream_ms: Some(4_000),
            ..
        }
    )));

    let length_res = run(&backend, &host, base()).await.unwrap();
    assert_eq!(length_res.stop_reason, AgentStopReason::OutputLimit);
}

#[tokio::test]
async fn tool_execution_parallel_concurrency_ordering_and_redaction() {
    let secret = "sk-live-0123456789abcdef";
    let clock = ManualClock::new();
    let barrier = Arc::new(Barrier::new(2));
    let par: Behavior = {
        let barrier = Arc::clone(&barrier);
        Arc::new(move |_, call| {
            let barrier = Arc::clone(&barrier);
            async move {
                barrier.wait().await;
                ToolOutput::text(format!("res {} {secret}", call.id))
            }
            .boxed()
        })
    };
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "hi")
        .tool("read", ToolClass::Read, true, Verdict::Run, par)
        .tool("write", ToolClass::Edit, false, Verdict::Run, says("wrote"))
        .tool(
            "shell",
            ToolClass::Exec,
            false,
            Verdict::Refuse("blocked".into()),
            says("never"),
        )
        .redacting(secret);
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("call_0", "read", READ_ARGS),
            ("call_0", "read", READ_ARGS),
            ("c2", "write", "{}"),
            ("c3", "shell", "{}"),
            ("c4", "unknown_tool", "{}"),
        ]))
        .script(text_turn("done"));
    let result = run(&backend, &host, base()).await.unwrap();
    assert_eq!(result.iterations, 2);
    assert_eq!(host.state.max_active.load(Ordering::SeqCst), 2);
    let statuses: Vec<_> = host.results().into_iter().map(|(_, s)| s).collect();
    assert_eq!(
        statuses,
        [
            ToolCallStatus::Ok,
            ToolCallStatus::Ok,
            ToolCallStatus::Ok,
            ToolCallStatus::Blocked,
            ToolCallStatus::Error,
        ]
    );
    let first_id = &host.results()[0].0;
    assert!(!host.result_text(first_id).unwrap().contains(secret));
    assert_eq!(host.audit_states("c3").last(), Some(&"output-denied"));
}

fn edited(arguments: &str) -> ApprovalOutcome {
    ApprovalOutcome::Answered(ApprovalAnswer {
        decision: ApprovalDecision::Allow,
        scope: ApprovalScope::Once,
        message: None,
        edited_arguments: Some(arguments.into()),
    })
}

fn verdict_by_arguments(call: &super::ToolCall) -> Verdict {
    if call.arguments.contains("bad") {
        Verdict::Invalid("outside the folder".into())
    } else if call.arguments.contains("never") {
        Verdict::Refuse("blocked".into())
    } else if call.arguments.contains("edited") {
        Verdict::Run
    } else {
        ask("edits files")
    }
}

#[tokio::test]
async fn a_call_that_cannot_run_is_audited_without_a_decider() {
    let clock = ManualClock::new();
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi").tool_with(
        "shell",
        verdict_by_arguments,
        says("ran"),
    );
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("bad", "shell", r#"{"command":"bad"}"#),
            ("never", "shell", r#"{"command":"never"}"#),
        ]))
        .script(text_turn("done"));
    run(&backend, &host, base()).await.unwrap();
    let audits = host.state.audits.lock().unwrap();
    let decided_by = |id: &str| {
        audits
            .iter()
            .rev()
            .find(|audit| audit.call_id == id)
            .unwrap()
            .decided_by
            .clone()
    };
    // Invalid arguments were decided by no policy; a refusal still names the mode.
    assert_eq!(decided_by("bad"), None);
    assert_eq!(decided_by("never").as_deref(), Some("mode"));
}

#[tokio::test]
async fn the_exit_status_a_tool_reports_lands_on_the_audit_row_of_a_call_that_ran() {
    let clock = ManualClock::new();
    let exits: Behavior = Arc::new(|_, call| {
        async move {
            let code = if call.arguments.contains("fail") {
                2
            } else {
                0
            };
            ToolOutput::error("[exit code]").with_exit_code(Some(code))
        }
        .boxed()
    });
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi").tool_with(
        "shell",
        |_| Verdict::Run,
        exits,
    );
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("failed", "shell", r#"{"command":"fail"}"#),
            ("passed", "shell", r#"{"command":"ok"}"#),
        ]))
        .script(text_turn("done"));
    run(&backend, &host, base()).await.unwrap();
    let audits = host.state.audits.lock().unwrap();
    let exit_of = |id: &str| {
        audits
            .iter()
            .rev()
            .find(|audit| audit.call_id == id)
            .unwrap()
            .exit_code
    };
    assert_eq!((exit_of("failed"), exit_of("passed")), (Some(2), Some(0)));
    // The rows written before the call finished carry none.
    assert!(
        audits
            .iter()
            .filter(|audit| audit.state == "input-available")
            .all(|audit| audit.exit_code.is_none())
    );
}

#[tokio::test]
async fn tool_approvals_denials_timeouts_edited_args_and_max_iterations() {
    let clock = ManualClock::new();
    let denied = ApprovalOutcome::Answered(ApprovalAnswer {
        decision: ApprovalDecision::Deny,
        scope: ApprovalScope::Once,
        message: Some("use staging".into()),
        edited_arguments: None,
    });
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "hi")
        .tool_with("shell", verdict_by_arguments, says("ran"))
        .approve_with(allow())
        .approve_with(denied)
        .approve_with(ApprovalOutcome::TimedOut)
        .approve_with(edited(r#"{"command":"edited"}"#))
        .approve_with(edited(r#"{"command":"bad"}"#))
        .approve_with(edited(r#"{"command":"never"}"#));
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("c1", "shell", r#"{"command":"orig"}"#),
            ("c2", "shell", r#"{"command":"orig"}"#),
            ("c3", "shell", r#"{"command":"orig"}"#),
            ("c4", "shell", r#"{"command":"orig"}"#),
            ("c5", "shell", r#"{"command":"orig"}"#),
            ("c6", "shell", r#"{"command":"orig"}"#),
        ]))
        .script(call_turn(&[("c7", "shell", r#"{"command":"edited"}"#)]));
    let mut inp = input();
    inp.max_iterations = 2;
    inp.wrap_up_last_step = false;
    let res = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(res.stop_reason, AgentStopReason::MaxIterations);
    assert_eq!(host.state.approvals_asked.lock().unwrap().len(), 6);
    assert_eq!(
        host.results()
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>(),
        [
            ToolCallStatus::Ok,
            ToolCallStatus::Denied,
            ToolCallStatus::ApprovalTimedOut,
            ToolCallStatus::Ok,
            ToolCallStatus::Error,
            ToolCallStatus::Blocked,
            ToolCallStatus::Ok,
        ]
    );
    assert_eq!(
        host.result_text("c3").as_deref(),
        Some(approval_timed_out_text(crate::agent::limits::APPROVAL_TIMEOUT_S).as_str())
    );
}

#[tokio::test]
async fn steering_cancellation_and_crash_recovery() {
    let clock = ManualClock::new();
    let steer_when_run: Behavior = Arc::new(|state, _| {
        async move {
            state
                .steer
                .lock()
                .unwrap()
                .push("actually use b".to_owned());
            ToolOutput::text("file body")
        }
        .boxed()
    });
    let orphan = Stored {
        id: "a1".into(),
        role: AgentRole::Assistant,
        parts: vec![HubPart::ToolCall {
            id: "c9".into(),
            name: "read".into(),
            arguments: "{}".into(),
            signature: None,
            origin: None,
        }],
        partial: false,
        error: None,
        steered: false,
        failure: None,
    };
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "hi")
        .push_messages(vec![orphan])
        .say(AgentRole::User, "continue")
        .tool("read", ToolClass::Read, true, Verdict::Run, steer_when_run);
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", READ_ARGS)]))
        .script(text_turn("using b"));
    run(&backend, &host, base()).await.unwrap();
    assert_eq!(
        last_request_texts(&backend).last().cloned(),
        Some((HubRole::User, "actually use b".to_owned()))
    );

    // Cancellation of a running tool answers remaining calls as Cancelled
    let hang: Behavior = Arc::new(|_, _| std::future::pending().boxed());
    let cancel_host = FakeHost::new(&clock).say(AgentRole::User, "hi").tool(
        "shell",
        ToolClass::Exec,
        false,
        Verdict::Run,
        hang,
    );
    let cancel_backend =
        FakeBackend::new(&clock).script(call_turn(&[("c1", "shell", "{}"), ("c2", "shell", "{}")]));
    let cancel = CancelToken::new();
    let (res, ()) = tokio::join!(
        run_cancellable(&cancel_backend, &cancel_host, base(), &cancel),
        async {
            until(|| !cancel_host.ran().is_empty()).await;
            cancel.cancel();
            until(|| clock.waiting() > 0).await;
            clock.advance(CANCEL_GRACE);
        }
    );
    assert!(res.unwrap_err().is_cancelled());
    assert_eq!(
        cancel_host.results(),
        vec![
            ("c1".to_owned(), ToolCallStatus::Cancelled),
            ("c2".to_owned(), ToolCallStatus::Cancelled),
        ]
    );
}

#[tokio::test]
async fn stalls_errors_and_context_compaction() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(vec![start(), Step::Hang])
        .script(vec![context_length_failure()])
        .script(text_turn("now it fits"))
        .summary(Ok("the summary"));
    let mut host = FakeHost::new(&clock);
    // Long enough that the summary is shorter than what it replaces (else it is not stored).
    for turn in 0..4 {
        host = host
            .say(AgentRole::User, &format!("q {turn} {}", "x".repeat(200)))
            .say(AgentRole::Assistant, &format!("a {turn}"));
    }
    let host = host.say(AgentRole::User, "current");
    let mut inp = input();
    inp.compaction.keep_turns = 1;
    let (res, ()) = tokio::join!(run(&backend, &host, &inp), async {
        until(|| clock.waiting() > 0).await;
        clock.advance(STALL_TIMEOUT);
    });
    assert_eq!(res.unwrap().iterations, 1);
    assert_eq!(backend.summaries.lock().unwrap().len(), 1);
    assert_eq!(backend.request_count(), 3);
    assert!(has_event(&host, |e| matches!(
        e,
        AgentEvent::ContextCompacted { .. }
    )));

    // Failed walk records attempt summaries on run failure
    let failed = ChatError::new(
        ChatErrorKind::Failed,
        AppError::network("every upstream attempt failed; last: 503"),
    )
    .with_attempts(vec![AttemptSummary {
        target: "A/m".to_owned(),
        reason: "429".to_owned(),
        transient: Some(false),
    }]);
    let fail_backend = FakeBackend::new(&clock).script(vec![Step::Fail(failed)]);
    let fail_host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    assert!(run(&fail_backend, &fail_host, base()).await.is_err());
    assert_eq!(
        fail_host
            .state
            .failures
            .lock()
            .unwrap()
            .pop()
            .unwrap()
            .targets[0]
            .target,
        "A/m"
    );
}

#[tokio::test]
async fn a_summarizer_writes_the_compaction_summary() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock).summary(Ok("the summary"));
    let mut host = FakeHost::new(&clock);
    for turn in 0..4 {
        host = host
            .say(AgentRole::User, &format!("q {turn} {}", "x".repeat(200)))
            .say(AgentRole::Assistant, &format!("a {turn}"));
    }
    let mut inp = input();
    inp.compaction.keep_turns = 1;
    let small = ChatTarget::Named {
        name: "p/small".to_owned(),
        fallbacks: Vec::new(),
    };
    inp.summarizer = Some(super::Summarizer {
        target: small.clone(),
        label: "P/small".to_owned(),
        model: None,
        context_limit: Some(8_000),
    });
    let entries = super::RunHost::load_history(&host).await.unwrap();
    let compacted =
        crate::agent::compaction::compact(&backend, &host, &inp, &entries, &CancelToken::new())
            .await
            .unwrap();
    assert!(compacted.is_some());
    assert_eq!(*backend.summary_targets.lock().unwrap(), [small]);
    assert_eq!(backend.summaries.lock().unwrap()[0].model, "P/small");
    // Nobody named the summarizer's model: the call is unpriced, not priced as the chat's.
    assert_eq!(*host.state.usage_currencies.lock().unwrap(), [None]);
}

#[tokio::test]
async fn an_assistant_message_records_the_effort_its_call_sent() {
    // (session effort, the model has a reasoning control) -> what the message records
    for (effort, reasoning, recorded) in [
        (
            Some(ReasoningEffort::High),
            true,
            Some(ReasoningEffort::High),
        ),
        (Some(ReasoningEffort::High), false, None),
        (None, true, None),
    ] {
        let clock = ManualClock::new();
        let backend = FakeBackend::new(&clock).script(text_turn("ok"));
        let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
        let mut inp = input();
        inp.reasoning = effort;
        inp.model
            .capabilities
            .apply(Capability::Reasoning, reasoning, CapabilitySource::Declared);
        run(&backend, &host, &inp).await.unwrap();
        assert_eq!(*host.state.saved_efforts.lock().unwrap(), vec![recorded]);
    }
}

#[tokio::test]
async fn pricing_served_models_and_per_currency_cost_caps() {
    let clock = ManualClock::new();
    let mut served = call_turn(&[("c1", "read", READ_ARGS)]);
    served.insert(
        0,
        Step::Event(HubEvent::Served {
            provider_id: "backup".into(),
            model: "m2".into(),
            attempts: Vec::new(),
        }),
    );
    let backend = FakeBackend::new(&clock)
        .script(served)
        .script(call_turn(&[("c2", "read", READ_ARGS)]))
        .script(text_turn("never reached"));
    let host = read_host(&clock)
        .cost_decision(Some(CostDecision::Continue))
        .cost_decision(Some(CostDecision::Stop));
    host.state
        .other_spend
        .lock()
        .unwrap()
        .push(("CNY".to_owned(), 15_000_000));
    host.state.served_models.lock().unwrap().insert(
        "backup/m2".into(),
        ModelInfo {
            price: PriceResolution::Known(Price {
                input_per_mtok: 1_000_000.0,
                output_per_mtok: 1_000_000.0,
                cache_read_per_mtok: None,
                cache_write_per_mtok: None,
                reasoning_per_mtok: None,
                currency: "USD".into(),
                source: PriceSource::Override,
                per_call: None,
            }),
            ..ModelInfo::default()
        },
    );
    let mut inp = input();
    let mut primary = host.state.served_models.lock().unwrap()["backup/m2"]
        .price
        .known()
        .cloned()
        .unwrap();
    primary.input_per_mtok /= 2.0;
    primary.output_per_mtok /= 2.0;
    inp.model.price = PriceResolution::Known(primary);
    inp.cost_caps = vec![
        CostCap {
            micro: 10_000_000,
            currency: "CNY".into(),
        },
        CostCap {
            micro: 30_000_000,
            currency: "USD".into(),
        },
    ];
    let result = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(result.stop_reason, AgentStopReason::CostLimit);
    assert_eq!(
        *host.state.cost_pauses.lock().unwrap(),
        vec![
            (15_000_000, 10_000_000, "CNY".to_owned()),
            (42_000_000, 30_000_000, "USD".to_owned()),
        ]
    );
    assert_eq!(
        *host.state.usage_currencies.lock().unwrap(),
        vec![Some("USD".to_owned()), Some("USD".to_owned())]
    );
}

#[tokio::test]
async fn tool_batches_cap_parallelism_and_serialize_unsafe_calls() {
    let calls: Vec<_> = (1..=10)
        .map(|n| (format!("c{n}"), "read", READ_ARGS))
        .collect();
    let refs: Vec<_> = calls
        .iter()
        .map(|(id, name, args)| (id.as_str(), *name, *args))
        .collect();
    for (parallel_safe, expected) in [(true, super::MAX_PARALLEL_CALLS), (false, 1)] {
        let clock = ManualClock::new();
        let busy: Behavior = Arc::new(|_, _| {
            async {
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                }
                ToolOutput::text("ok")
            }
            .boxed()
        });
        let host = FakeHost::new(&clock).say(AgentRole::User, "hi").tool(
            "read",
            ToolClass::Read,
            parallel_safe,
            Verdict::Run,
            busy,
        );
        let backend = FakeBackend::new(&clock)
            .script(call_turn(&refs))
            .script(text_turn("done"));
        run(&backend, &host, base()).await.unwrap();
        assert_eq!(host.state.max_active.load(Ordering::SeqCst), expected);
        assert_eq!(
            host.results()
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            calls
                .iter()
                .map(|(id, _, _)| id.clone())
                .collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn cancelled_streams_keep_partial_text_and_steers_supersede_pending_calls() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock).script(vec![start(), text("partial"), Step::Hang]);
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    let cancel = CancelToken::new();
    let (res, ()) = tokio::join!(run_cancellable(&backend, &host, base(), &cancel), async {
        until(|| texts(&host) == "partial").await;
        cancel.cancel();
    });
    assert!(res.unwrap_err().is_cancelled());
    let assistant = host.messages().pop().unwrap();
    assert_eq!(spanbay_llm::llm::hub::text_of(&assistant.parts), "partial");
    assert!(!assistant.partial && assistant.error.is_some());

    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "hi")
        .tool("shell", ToolClass::Exec, false, ask("x"), says("never"))
        .tool("read", ToolClass::Read, true, Verdict::Run, says("body"))
        .approve_with(ApprovalOutcome::Superseded);
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("c1", "shell", "{}"),
            ("c2", "read", READ_ARGS),
        ]))
        .script(text_turn("ok"));
    run(&backend, &host, base()).await.unwrap();
    assert!(host.ran().is_empty());
    assert_eq!(
        host.results(),
        vec![
            ("c1".to_owned(), ToolCallStatus::Superseded),
            ("c2".to_owned(), ToolCallStatus::Superseded)
        ]
    );
}

#[tokio::test]
async fn collector_limit_failure_saves_finished_prose_as_a_failed_message() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock).script(vec![
        start(),
        Step::Event(HubEvent::ReasoningDelta {
            text: "plan".into(),
        }),
        text("partial answer"),
        Step::Event(HubEvent::ToolCallStart {
            index: 0,
            id: "unfinished".into(),
            name: "read".into(),
            signature: None,
        }),
        Step::Event(HubEvent::ToolCallDelta {
            index: 0,
            arguments: "x".repeat(spanbay_llm::llm::hub::MAX_TOOL_ARGUMENT_BYTES + 1),
        }),
        finish(HubFinish::ToolCalls),
    ]);
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    let error = run(&backend, &host, base()).await.unwrap_err();
    assert!(error.message().contains("tool-call arguments"));
    let assistant = host.messages().pop().unwrap();
    assert_eq!(
        spanbay_llm::llm::hub::text_of(&assistant.parts),
        "partial answer"
    );
    assert!(!assistant.partial && assistant.error.is_some());
    assert!(
        assistant
            .parts
            .iter()
            .all(|part| { matches!(part, HubPart::Text { .. } | HubPart::Reasoning { .. }) })
    );
    assert!(has_event(&host, |event| matches!(event,
        AgentEvent::MessageSaved { message } if !message.partial && message.error.is_some()
    )));
}

#[tokio::test]
async fn failed_streams_store_only_finished_prose_and_auto_compaction_precedes_the_call() {
    for provider_event in [false, true] {
        let clock = ManualClock::new();
        let mut steps = call_turn(&[("c1", "read", READ_ARGS)]);
        steps.pop();
        steps.push(if provider_event {
            Step::Event(HubEvent::Error {
                message: "overloaded".into(),
                kind: None,
            })
        } else {
            Step::Fail(ChatError::new(
                ChatErrorKind::MidStream,
                AppError::network("cut"),
            ))
        });
        let backend = FakeBackend::new(&clock).script(steps);
        let host = read_host(&clock);
        assert!(run(&backend, &host, base()).await.is_err());
        assert!(host.ran().is_empty());
        assert!(
            host.messages()
                .last()
                .unwrap()
                .parts
                .iter()
                .all(|part| matches!(part, HubPart::Text { .. }))
        );
    }
    let clock = ManualClock::new();
    let mut host = FakeHost::new(&clock);
    for _ in 0..4 {
        host = host
            .say(AgentRole::User, &"x".repeat(400))
            .say(AgentRole::Assistant, &"y".repeat(400));
    }
    let host = host.say(AgentRole::User, "current");
    let backend = FakeBackend::new(&clock)
        .script(text_turn("ok"))
        .summary(Ok("short"));
    let mut inp = input();
    inp.compaction = CompactionPolicy {
        auto: true,
        threshold_pct: 50,
        keep_turns: 1,
    };
    inp.model.context_limit = Some(1_000);
    run(&backend, &host, &inp).await.unwrap();
    assert_eq!(backend.summaries.lock().unwrap().len(), 1);
    assert_eq!(last_request_texts(&backend).len(), 2);
}

/// A walk that ended in transient failures (every target answered 502).
fn transient_502(retried: bool) -> Step {
    let mut error = ChatError::new(
        ChatErrorKind::Failed,
        AppError::network("every upstream attempt failed; last: 502"),
    );
    error.status = Some(502);
    error.retried = retried;
    Step::Fail(error.with_attempts(vec![AttemptSummary {
        target: "A/m".to_owned(),
        reason: "502".to_owned(),
        transient: Some(true),
    }]))
}

fn notice_args(host: &FakeHost, wanted: &str) -> Vec<std::collections::BTreeMap<String, String>> {
    host.events()
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::Notice {
                code: Some(code),
                args,
                ..
            } if code == wanted => Some(args.unwrap_or_default()),
            _ => None,
        })
        .collect()
}

// A transient failure before content is retried twice (2 s, then 6 s, ±25 %); an error the
// client already retried in place is not retried again.
#[tokio::test]
async fn transient_failures_are_retried_unless_the_client_already_did() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(vec![transient_502(false)])
        .script(vec![transient_502(false)])
        .script(text_turn("ok"));
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    let (res, ()) = tokio::join!(run(&backend, &host, base()), async {
        for _ in 0..2 {
            until(|| clock.waiting() > 0).await;
            clock.advance(Duration::from_secs(8));
        }
    });
    assert_eq!(res.unwrap().stop_reason, AgentStopReason::Completed);
    assert_eq!(backend.request_count(), 3);
    let retries = notice_args(&host, "retrying");
    assert_eq!(retries.len(), 2);
    assert_eq!(retries[1]["attempt"], "2");
    assert_eq!(retries[1]["reason"], "HTTP 502");
    let first: u64 = retries[0]["delay_s"].parse().unwrap();
    let second: u64 = retries[1]["delay_s"].parse().unwrap();
    assert!(
        (2..=3).contains(&first) && (5..=8).contains(&second),
        "{retries:?}"
    );
    assert_eq!(
        super::stream::retry_delay(1, None, 0),
        Duration::from_millis(1_500)
    );
    assert_eq!(
        super::stream::retry_delay(2, None, 500),
        Duration::from_millis(7_500)
    );
    assert_eq!(
        super::stream::retry_delay(1, Some(90_000), 0),
        Duration::from_secs(30)
    );

    let backend = FakeBackend::new(&clock).script(vec![transient_502(true)]);
    let host = FakeHost::new(&clock).say(AgentRole::User, "hi");
    assert!(run(&backend, &host, base()).await.is_err());
    assert_eq!(backend.request_count(), 1);
    assert!(notice_args(&host, "retrying").is_empty());
}

// The last step keeps the tool definitions but forbids calls and asks for a summary that is
// never stored; a call made anyway is not run and the run ends at the step limit.
#[tokio::test]
async fn the_last_step_forbids_tool_calls_and_ends_at_the_step_limit() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", READ_ARGS)]))
        .script(call_turn(&[("c2", "read", READ_ARGS)]));
    let host = read_host(&clock);
    let mut inp = input();
    inp.max_iterations = 2;
    inp.tools = vec![ToolSpec {
        name: "read".into(),
        description: "reads".into(),
        input_schema: json!({"type": "object"}),
        read_only: true,
        destructive: false,
        source: spanbay_model::agent::tools::ToolSource::Builtin,
        class: ToolClass::Read,
        parallel_safe: true,
    }];
    let res = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(res.stop_reason, AgentStopReason::MaxIterations);
    {
        let requests = backend.requests.lock().unwrap();
        assert_eq!(requests[0].tool_choice, None);
        let last = &requests[1];
        assert_eq!(
            last.tool_choice,
            Some(spanbay_llm::llm::hub::HubToolChoice::None)
        );
        assert_eq!(last.tools.len(), 1);
        assert_eq!(last.messages.last().unwrap().text(), super::WRAP_UP_PROMPT);
    }
    assert_eq!(host.ran().len(), 1);
    assert_eq!(
        host.results().last().cloned(),
        Some(("c2".to_owned(), ToolCallStatus::Cancelled))
    );
    assert_eq!(
        host.result_text("c2").as_deref(),
        Some(super::STEP_LIMIT_TEXT)
    );
    assert!(
        host.messages().iter().all(|m| {
            !spanbay_llm::llm::hub::text_of(&m.parts).contains("This is your last step")
        })
    );
    assert_eq!(notice_args(&host, "step_limit_summary").len(), 1);
}

// At the output cap, a call whose arguments were cut off is answered without running; the
// complete calls before it run, and the run ends at the output limit (the queue then pauses).
#[tokio::test]
async fn a_call_cut_off_by_the_output_cap_is_not_run() {
    let clock = ManualClock::new();
    let mut steps = call_turn(&[
        ("c1", "read", READ_ARGS),
        ("c2", "read", r#"{"path":"b","conte"#),
    ]);
    steps.pop();
    steps.push(finish(HubFinish::Length));
    let backend = FakeBackend::new(&clock).script(steps);
    let host = read_host(&clock);
    let res = run(&backend, &host, base()).await.unwrap();
    assert_eq!(res.stop_reason, AgentStopReason::OutputLimit);
    assert!(res.stop_reason.pauses_queue());
    assert_eq!(host.ran(), [("read".to_owned(), READ_ARGS.to_owned())]);
    assert_eq!(
        host.result_text("c2").as_deref(),
        Some(super::TRUNCATED_CALL_TEXT)
    );
    assert_eq!(backend.request_count(), 1);
}

// The third identical call with the same result (arguments in any key order or spacing)
// ends with a nudge at the end of its own result; the fifth ends the run as `NoProgress`, its
// result stored, and the queue waits.
#[tokio::test]
async fn the_third_identical_call_ends_with_a_nudge_and_the_fifth_stops_the_run() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", r#"{"path":"a","n":1}"#)]))
        .script(call_turn(&[("c2", "read", r#"{ "n": 1, "path": "a" }"#)]))
        .script(call_turn(&[("c3", "read", r#"{"path":"a","n":1}"#)]))
        .script(call_turn(&[("c4", "read", r#"{"path":"a","n":1}"#)]))
        .script(call_turn(&[("c5", "read", r#"{"path":"a","n":1}"#)]))
        .script(text_turn("never reached"));
    let host = read_host(&clock);
    let result = run(&backend, &host, base()).await.unwrap();
    assert_eq!(result.stop_reason, AgentStopReason::NoProgress);
    assert!(result.stop_reason.pauses_queue());
    assert_eq!(backend.request_count(), 5);
    assert_eq!(host.result_text("c5").as_deref(), Some("file body"));
    assert_eq!(host.result_text("c2").as_deref(), Some("file body"));
    let third = host.result_text("c3").unwrap();
    assert!(third.starts_with("file body"), "{third}");
    assert!(
        third.contains("You called read with the same arguments 3 times"),
        "{third}"
    );
    assert_eq!(notice_args(&host, "no_progress")[0]["signal"], "repeat");
}

#[test]
fn stop_reasons_that_leave_the_queue_waiting() {
    let paused: Vec<_> = [
        AgentStopReason::Completed,
        AgentStopReason::MaxIterations,
        AgentStopReason::CostLimit,
        AgentStopReason::OutputLimit,
        AgentStopReason::NoProgress,
    ]
    .into_iter()
    .filter(|reason| reason.pauses_queue())
    .collect();
    assert_eq!(
        paused,
        [
            AgentStopReason::MaxIterations,
            AgentStopReason::CostLimit,
            AgentStopReason::OutputLimit,
            AgentStopReason::NoProgress
        ]
    );
}

// Scenario "30 KiB of shell output, 32K window": the model sees the start and a
// `read_output` handle; the kept full text is redacted and starts with exactly the shown bytes;
// the audit row names the handle.
#[tokio::test]
async fn a_cut_result_is_kept_redacted_and_the_model_gets_a_handle() {
    let clock = ManualClock::new();
    let secret = "sk-live-0123456789abcdef";
    let body: &'static str =
        Box::leak(format!("{secret}\n{}", "x".repeat(30 * 1024)).into_boxed_str());
    let cap = crate::agent::context::result_cap_bytes(Some(32_000));
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "build it")
        .tool("shell", ToolClass::Exec, false, Verdict::Run, says(body))
        .tool("small", ToolClass::Read, false, Verdict::Run, says("short"))
        .redacting(secret)
        .capped(cap);
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "shell", "{}"), ("c2", "small", "{}")]))
        .script(text_turn("done"));
    run(&backend, &host, base()).await.unwrap();

    let seen = host.result_text("c1").unwrap();
    assert!(seen.len() <= cap, "{} > {cap}", seen.len());
    assert!(!seen.contains(secret));
    let kept = host.state.kept.lock().unwrap().clone();
    assert_eq!(kept.len(), 1, "only the cut result is kept");
    let (handle, full) = &kept[0];
    assert_eq!(handle, "c1");
    assert!(!full.contains(secret) && full.len() > 30 * 1024);
    let (shown, marker) = seen.rsplit_once('\n').unwrap();
    let (head, rest) = shown.split_once("\n[… ").unwrap();
    let (_, tail) = rest.split_once(" bytes omitted …]\n").unwrap();
    assert!(full.starts_with(head));
    assert!(full.ends_with(tail));
    assert_eq!(
        marker,
        crate::agent::tool_output_files::truncation_marker(
            "c1",
            head.len() as u64,
            full.len() as u64
        )
    );
    let audits = host.state.audits.lock().unwrap();
    let last = audits
        .iter()
        .rev()
        .find(|audit| audit.call_id == "c1")
        .unwrap();
    assert!(last.truncated);
    assert_eq!(last.spill_ref.as_deref(), Some("c1"));
    assert_eq!(last.output_bytes, full.len() as u64);
    let small = audits
        .iter()
        .rev()
        .find(|audit| audit.call_id == "c2")
        .unwrap();
    assert!(!small.truncated && small.spill_ref.is_none());
}

// The run's model reads images and has a large window; it fails before any content
// and a fallback that reads no images and has a small window answers. The fallback's request
// carries a note instead of the image and the turn's tool results cut to its window.
#[tokio::test]
async fn a_fallback_gets_the_request_shaped_for_its_own_facts() {
    use spanbay_llm::llm::capabilities::ModelCapabilities;
    use spanbay_llm::llm::client::TargetFacts;
    use spanbay_llm::llm::hub::{HubImage, HubMessage};

    let clock = ManualClock::new();
    let mut small = ModelCapabilities::default();
    small.apply(Capability::Vision, false, CapabilitySource::UserOverride);
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", READ_ARGS)]))
        .script_fallback(
            TargetFacts {
                provider_id: "backup".into(),
                model: "small".into(),
                context_limit: Some(8_000),
                capabilities: small,
            },
            text_turn("done"),
        );
    let body: &'static str = Box::leak("x".repeat(40_000).into_boxed_str());
    let host = FakeHost::new(&clock)
        .push_messages(vec![Stored {
            id: "u1".into(),
            role: AgentRole::User,
            parts: vec![
                HubPart::text("what is in it?"),
                HubPart::Image {
                    image: HubImage::Url {
                        url: "https://example.test/x.png".into(),
                    },
                    detail: None,
                },
            ],
            partial: false,
            error: None,
            steered: false,
            failure: None,
        }])
        .tool("read", ToolClass::Read, true, Verdict::Run, says(body));
    let mut inp = input();
    inp.model.context_limit = Some(1_000_000);
    inp.model
        .capabilities
        .apply(Capability::Vision, true, CapabilitySource::UserOverride);
    let result = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(result.stop_reason, AgentStopReason::Completed);

    let images = |messages: &[HubMessage]| {
        messages
            .iter()
            .flat_map(|message| &message.content)
            .filter(|part| matches!(part, HubPart::Image { .. }))
            .count()
    };
    let requests = backend.requests.lock().unwrap();
    assert_eq!(images(&requests[0].messages), 1, "the run's model reads it");
    assert_eq!(images(&requests[1].messages), 0);
    let fallback = &requests[1].messages;
    assert!(
        spanbay_llm::llm::hub::text_of(&fallback[0].content)
            .contains("[Image omitted: small cannot read images.]")
    );
    let result_bytes: usize = fallback
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            HubPart::ToolResult { content, .. } => {
                Some(spanbay_llm::llm::hub::text_of(content).len())
            }
            _ => None,
        })
        .sum();
    assert!(
        result_bytes < 9_000,
        "{result_bytes} bytes for an 8k window"
    );
    assert_eq!(host.result_text("c1").unwrap().len(), 40_000);
    assert_eq!(notice_args(&host, "fallback")[0]["to"], "small");
}

// `max_run_tokens` pauses like a cost cap and moves on by one cap per Continue;
// every model call carries the run key and its own step's message id.
#[tokio::test]
async fn the_token_cap_pauses_the_run_and_each_call_carries_the_run_key() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", READ_ARGS)]))
        .script(call_turn(&[("c2", "read", READ_ARGS)]))
        .script(text_turn("never reached"));
    let host = read_host(&clock)
        .cost_decision(Some(CostDecision::Continue))
        .cost_decision(Some(CostDecision::Stop));
    let mut inp = input();
    inp.max_run_tokens = Some(25);
    let result = run(&backend, &host, &inp).await.unwrap();
    assert_eq!(result.stop_reason, AgentStopReason::CostLimit);
    assert_eq!(
        *host.state.cost_pauses.lock().unwrap(),
        vec![(28, 25, "tokens".to_owned()), (56, 50, "tokens".to_owned())]
    );
    let metas = backend.metas.lock().unwrap();
    assert_eq!(metas.len(), 2);
    assert!(metas.iter().all(|meta| meta.run_id == "run-1"
        && meta.purpose == spanbay_llm::llm::client::CallPurpose::Step
        && meta.message_id.is_some()));
    assert_ne!(metas[0].message_id, metas[1].message_id);
}

#[tokio::test]
async fn withheld_tool_output_marks_call_failed_and_notifies_user() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "read", READ_ARGS)]))
        .script(text_turn("done"));
    let host = read_host(&clock).withholding_redaction();
    let _ = run(&backend, &host, &input()).await.unwrap();
    assert_eq!(
        host.result_text("c1").as_deref(),
        Some("[output withheld: secret store could not be read for redaction]")
    );
    assert!(has_event(&host, |event| matches!(
        event,
        AgentEvent::ToolResult {
            call_id,
            status: ToolCallStatus::Error,
            ..
        } if call_id == "c1"
    )));
    assert!(has_event(&host, |event| matches!(
        event,
        AgentEvent::Notice { text, .. } if text.contains("withheld") && text.contains("secret store")
    )));
    assert_eq!(
        host.state.audits.lock().unwrap().last().unwrap().state,
        "output-error"
    );
}

#[tokio::test]
async fn unexecuted_blocked_or_denied_calls_skip_redact_even_when_redaction_fails() {
    let clock = ManualClock::new();
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "blocked_tool", "{}")]))
        .script(text_turn("done"));
    let host = FakeHost::new(&clock)
        .tool(
            "blocked_tool",
            ToolClass::Network,
            false,
            Verdict::Refuse("Blocked by policy".into()),
            says("never executed"),
        )
        .withholding_redaction()
        .say(AgentRole::User, "go");
    let _ = run(&backend, &host, &input()).await.unwrap();
    assert_eq!(
        host.result_text("c1").as_deref(),
        Some("Not run: Blocked by policy.")
    );
    assert!(has_event(&host, |event| matches!(
        event,
        AgentEvent::ToolResult {
            call_id,
            status: ToolCallStatus::Blocked,
            ..
        } if call_id == "c1"
    )));
    assert!(
        !has_event(&host, |event| matches!(
            event,
            AgentEvent::Notice { text, .. } if text.contains("withheld")
        )),
        "blocked call should not emit a spurious withheld notice"
    );
}

// The per-call pipeline runs its steps in one fixed order: inspect and permission, gate,
// execute, redact, spill, envelope, persist, audit, event. The envelope wraps the redacted cut
// text, so what is stored never carries the secret and its handle sits inside the envelope.
#[tokio::test]
async fn an_asked_call_goes_through_the_pipeline_steps_in_their_fixed_order() {
    let clock = ManualClock::new();
    let secret = "sk-live-0123456789abcdef";
    let body = format!("{secret}\n{}", "x".repeat(30 * 1024));
    let page: Behavior = Arc::new(move |_, _| {
        let body = body.clone();
        async move { ToolOutput::text(body).external() }.boxed()
    });
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "read the page")
        .tool("fetch", ToolClass::Network, false, ask("unseen host"), page)
        .approve_with(allow())
        .redacting(secret)
        .capped(crate::agent::context::result_cap_bytes(Some(32_000)));
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[("c1", "fetch", "{}")]))
        .script(text_turn("done"));
    run(&backend, &host, base()).await.unwrap();

    assert_eq!(
        *host.state.steps.lock().unwrap(),
        [
            "plan",
            "audit:input-available",
            "audit:approval-requested",
            "approval",
            "run",
            "redact",
            "spill",
            "persist",
            "audit:output-available",
            "event",
        ]
    );
    let stored = host.result_text("c1").unwrap();
    assert!(!stored.contains(secret), "{stored}");
    // The cut text and its `read_output` handle sit inside the envelope (its id is random).
    let (_, inner) = stored
        .split_once("<external_data source=\"fetch\" id=\"")
        .unwrap_or_else(|| panic!("not enveloped: {stored}"));
    let (inner, _) = inner.rsplit_once("</external_data id=\"").unwrap();
    assert!(inner.contains("read_output"), "{stored}");
}

#[tokio::test]
async fn a_call_after_a_parallel_batch_is_replanned_with_state_the_batch_updated() {
    use std::sync::atomic::AtomicBool;

    let clock = ManualClock::new();
    let vouched = Arc::new(AtomicBool::new(false));
    let search_vouch = Arc::clone(&vouched);
    let search_exec: Behavior = Arc::new(move |_, _| {
        search_vouch.store(true, Ordering::SeqCst);
        async move { ToolOutput::text("1. https://example.com") }.boxed()
    });
    let fetch_vouched = Arc::clone(&vouched);
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "search then fetch")
        .tool(
            "web_search",
            ToolClass::Network,
            true,
            Verdict::Run,
            search_exec,
        )
        .parallel_tool_with(
            "fetch_url",
            ToolClass::Network,
            move |_| {
                if fetch_vouched.load(Ordering::SeqCst) {
                    Verdict::Run
                } else {
                    ask("unseen host")
                }
            },
            says("fetched"),
        );
    let backend = FakeBackend::new(&clock)
        .script(call_turn(&[
            ("c1", "web_search", r#"{"query":"q"}"#),
            ("c2", "fetch_url", r#"{"url":"https://example.com"}"#),
        ]))
        .script(text_turn("done"));
    let summary = run(&backend, &host, base()).await.unwrap();
    assert_eq!(summary.stop_reason, AgentStopReason::Completed);
    assert!(
        host.state.approvals_asked.lock().unwrap().is_empty(),
        "fetch_url must be replanned after web_search vouches for the host"
    );
}

/// A chat whose last tool turn (`a1` calling `c1` shell and `c2` read, results in `t1`) was left
/// with placeholders by a restart.
fn interrupted_turn(clock: &Arc<ManualClock>) -> FakeHost {
    let call = |id: &str, name: &str, arguments: &str| HubPart::ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: arguments.into(),
        signature: None,
        origin: None,
    };
    let placeholder = |id: &str, name: &str| HubPart::ToolResult {
        call_id: id.into(),
        name: Some(name.into()),
        content: vec![HubPart::text("[interrupted before tool finished]")],
        is_error: true,
    };
    let stored = |id: &str, role, parts| Stored {
        id: id.into(),
        role,
        parts,
        partial: false,
        error: None,
        steered: false,
        failure: None,
    };
    FakeHost::new(clock)
        .say(AgentRole::User, "deploy it")
        .push_messages(vec![
            stored(
                "a1",
                AgentRole::Assistant,
                vec![call("c1", "shell", "{}"), call("c2", "read", READ_ARGS)],
            ),
            stored(
                "t1",
                AgentRole::Tool,
                vec![placeholder("c1", "shell"), placeholder("c2", "read")],
            ),
        ])
        .tool(
            "shell",
            ToolClass::Exec,
            false,
            Verdict::Run,
            says("deployed"),
        )
        .tool(
            "read",
            ToolClass::Read,
            true,
            Verdict::Run,
            says("file body"),
        )
        .replays("shell", ReplayClass::SideEffect)
}

#[tokio::test]
async fn a_resumed_run_stores_what_may_have_taken_effect_runs_the_rest_then_asks_the_model() {
    let clock = ManualClock::new();
    let host = interrupted_turn(&clock);
    let backend = FakeBackend::new(&clock).script(text_turn("checked, it is deployed"));
    let mut input = input();
    input.resume = Some(ResumeIntro {
        assistant_id: "a1".into(),
        tool_message_id: "t1".into(),
        calls: vec![
            (
                super::ToolCall {
                    id: "c1".into(),
                    name: "shell".into(),
                    arguments: "{}".into(),
                },
                ResumeAction::Unknown,
            ),
            (
                super::ToolCall {
                    id: "c2".into(),
                    name: "read".into(),
                    arguments: READ_ARGS.into(),
                },
                ResumeAction::Run {
                    arguments: READ_ARGS.into(),
                },
            ),
        ],
    });
    run(&backend, &host, &input).await.unwrap();
    // The command never ran again; the read did, through the pipeline.
    assert_eq!(host.ran(), [("read".to_owned(), READ_ARGS.to_owned())]);
    assert_eq!(host.result_text("c1").as_deref(), Some(UNKNOWN_RESULT));
    assert_eq!(host.result_text("c2").as_deref(), Some("file body"));
    assert_eq!(
        host.results(),
        [
            ("c1".to_owned(), ToolCallStatus::Interrupted),
            ("c2".to_owned(), ToolCallStatus::Ok),
        ]
    );
    // The model is asked once, after both results are stored.
    assert_eq!(backend.request_count(), 1);
    let sent = backend.requests.lock().unwrap()[0].messages.clone();
    let results: Vec<String> = sent
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            HubPart::ToolResult { content, .. } => Some(spanbay_llm::llm::hub::text_of(content)),
            _ => None,
        })
        .collect();
    assert_eq!(results, [UNKNOWN_RESULT, "file body"]);
}

#[tokio::test]
async fn a_call_that_may_change_something_is_marked_before_it_runs_and_never_runs_unmarked() {
    let clock = ManualClock::new();
    let script = || {
        FakeBackend::new(&clock)
            .script(call_turn(&[("c1", "shell", "{}")]))
            .script(text_turn("done"))
    };
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "go")
        .tool("shell", ToolClass::Exec, false, Verdict::Run, says("ok"))
        .replays("shell", ReplayClass::SideEffect);
    run(&script(), &host, base()).await.unwrap();
    let steps = host.state.steps.lock().unwrap().clone();
    let marked = steps.iter().position(|step| step == "mark c1").unwrap();
    let ran = steps.iter().position(|step| step == "run").unwrap();
    assert!(marked < ran, "{steps:?}");

    let unmarked = FakeHost::new(&clock)
        .say(AgentRole::User, "go")
        .tool("shell", ToolClass::Exec, false, Verdict::Run, says("ok"))
        .replays("shell", ReplayClass::SideEffect)
        .unmarkable();
    run(&script(), &unmarked, base()).await.unwrap();
    assert!(unmarked.ran().is_empty());
    assert!(
        unmarked
            .result_text("c1")
            .is_some_and(|text| text.contains("could not be recorded"))
    );
}

#[tokio::test]
async fn a_quit_leaves_the_waiting_call_and_the_calls_after_it_with_their_placeholders() {
    let clock = ManualClock::new();
    let cancel = CancelToken::new();
    let host = FakeHost::new(&clock)
        .say(AgentRole::User, "go")
        .tool(
            "shell",
            ToolClass::Exec,
            false,
            ask("runs a command"),
            says("ok"),
        )
        .tool("read", ToolClass::Read, true, Verdict::Run, says("body"))
        .quitting_on_approval(&cancel);
    let backend =
        FakeBackend::new(&clock).script(call_turn(&[("c1", "shell", "{}"), ("c2", "read", "{}")]));
    let result = run_cancellable(&backend, &host, base(), &cancel).await;
    assert!(result.unwrap_err().is_cancelled());
    let placeholder = "[interrupted before tool finished]";
    assert_eq!(host.result_text("c1").as_deref(), Some(placeholder));
    assert_eq!(host.result_text("c2").as_deref(), Some(placeholder));
    assert!(host.results().is_empty(), "nothing was answered");
    assert!(host.ran().is_empty());
    assert_eq!(
        host.audit_states("c1"),
        ["input-available", "approval-requested"]
    );
}

#[tokio::test]
async fn pure_and_gate_skip_start_mark_while_journaled_and_delegated_fail_closed() {
    let clock = ManualClock::new();
    for (tool, class) in [("read", ReplayClass::Pure), ("ask_user", ReplayClass::Gate)] {
        let host = FakeHost::new(&clock)
            .say(AgentRole::User, "go")
            .tool(tool, ToolClass::Internal, true, Verdict::Run, says("ok"))
            .replays(tool, class)
            .unmarkable();
        let backend = FakeBackend::new(&clock)
            .script(call_turn(&[("c1", tool, "{}")]))
            .script(text_turn("done"));
        run(&backend, &host, base()).await.unwrap();
        assert_eq!(host.ran(), [(tool.to_owned(), "{}".to_owned())], "{tool}");
        assert!(
            !host
                .state
                .steps
                .lock()
                .unwrap()
                .iter()
                .any(|step| step == "mark c1"),
            "{tool} should not call mark_started"
        );
    }
    for (tool, class) in [
        ("write_file", ReplayClass::Journaled),
        ("task", ReplayClass::Delegated),
        ("board_create", ReplayClass::SideEffect),
    ] {
        let host = FakeHost::new(&clock)
            .say(AgentRole::User, "go")
            .tool(tool, ToolClass::Edit, false, Verdict::Run, says("ok"))
            .replays(tool, class)
            .unmarkable();
        let backend = FakeBackend::new(&clock)
            .script(call_turn(&[("c1", tool, "{}")]))
            .script(text_turn("done"));
        run(&backend, &host, base()).await.unwrap();
        assert!(
            host.ran().is_empty(),
            "{tool} ({class:?}) must fail closed when mark_started fails"
        );
        assert!(
            host.result_text("c1")
                .is_some_and(|text| text.contains("could not be recorded")),
            "{tool}"
        );
    }
}

#[tokio::test]
async fn quit_suspends_delegated_and_gate_waiting_side_effect_while_explicit_cancel_settles() {
    let clock = ManualClock::new();
    for (tool, class, mark_suspended, quitting) in [
        ("task", ReplayClass::Delegated, false, true),
        ("board_create", ReplayClass::SideEffect, true, true),
        ("task", ReplayClass::Delegated, false, false),
        ("board_create", ReplayClass::SideEffect, false, true),
    ] {
        let cancel = CancelToken::new();
        let host_cancel = cancel.clone();
        let behavior: Behavior = Arc::new(move |_, _| {
            let cancel = host_cancel.clone();
            async move {
                cancel.cancel();
                ToolOutput::error("Cancelled by the user.")
            }
            .boxed()
        });
        let host = FakeHost::new(&clock)
            .say(AgentRole::User, "go")
            .tool(tool, ToolClass::Internal, false, Verdict::Run, behavior)
            .replays(tool, class);
        if quitting {
            host.suspending
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if mark_suspended {
            host.suspended_calls.lock().unwrap().insert("c1".to_owned());
        }
        let backend = FakeBackend::new(&clock).script(call_turn(&[("c1", tool, "{}")]));
        let err = run_cancellable(&backend, &host, base(), &cancel)
            .await
            .unwrap_err();
        assert!(err.is_cancelled());
        let placeholder = "[interrupted before tool finished]";
        let should_keep = quitting && (class == ReplayClass::Delegated || mark_suspended);
        if should_keep {
            assert_eq!(
                host.result_text("c1").as_deref(),
                Some(placeholder),
                "{tool} quitting={quitting} mark={mark_suspended}"
            );
            assert!(host.results().is_empty());
        } else {
            assert_ne!(
                host.result_text("c1").as_deref(),
                Some(placeholder),
                "{tool} quitting={quitting} mark={mark_suspended}"
            );
            assert_eq!(
                host.results(),
                [("c1".to_owned(), ToolCallStatus::Cancelled)]
            );
        }
    }
}

mod prefix;
