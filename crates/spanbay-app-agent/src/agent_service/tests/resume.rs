//! Resuming after a restart through `AppState` against a fake upstream: a quit
//! keeps a waiting approval, the restart lists it and its answer resumes the run; a run that
//! crashed while a command ran never runs it again and a repeat asks first; a resume is taken
//! once; a new message dismisses an interrupted run; steers outlive the quit.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use spanbay_agent::agent::approvals::ApprovalAnswer;
use spanbay_agent::agent::gate::GateKind;
use spanbay_agent::agent::limits::MAX_RESUMES;
use spanbay_agent::agent::recovery::recover_on_start;
use spanbay_agent::agent::registry::ActiveRun;
use spanbay_agent::agent::resume::UNKNOWN_RESULT;
use spanbay_agent::agent::tools::board::{BOARD_CREATE, BOARD_PROPOSE_CHANGE};
use spanbay_agent::agent::tools::submit_plan::plan_card;
use spanbay_base::cancel::CancelToken;
use spanbay_base::time;
use spanbay_model::agent::board::{BoardDraft, BoardMode, BoardStatus, NodeOutput};
use spanbay_model::agent::resume::{
    PendingGate, PendingGateKind, PendingGateStatus, ReplayClass, ResumeState, RunCounters,
};
use spanbay_model::agent::{
    AgentQuestionAnswer, AgentRunKind, AgentRunStatus, AgentToolCallRecord, ApprovalDecision,
    ApprovalScope, FileChange, FileChangeKind, FileChangeStatus,
};
use spanbay_model::models::{Collection, Workspace};
use spanbay_model::settings::ToolApproval;
use spanbay_store::{agent, workspace};

use super::super::board_scheduler::replace_and_start;
use super::super::host::new_message;
use super::super::run::{finish, forget_steer, initial_summary, store_steer};
use super::super::{
    RestoredAnswer, agent_board_get, agent_board_resume, agent_gate_answer, agent_gates_restored,
    agent_plan_set, agent_queue_add, agent_queue_steer, agent_run_continue, agent_run_dismiss,
    agent_run_resume, agent_run_start, agent_run_steer, agent_run_stop, agent_session_bind_spanbay,
    agent_work_stop,
};
use super::run::{answer, chat, input, wait_until, watch, world};
use super::upstream::{
    Recorded, call_answer, has_tool_result, is_subagent, last_user_text, text_answer,
};
use super::*;

/// What the model reads for a call whose result the restart left unknown, in a request.
fn carries_unknown(request: &Recorded) -> bool {
    request.body.to_string().contains("Result unknown")
}

fn once(decision: ApprovalDecision) -> RestoredAnswer {
    RestoredAnswer::Approval(ApprovalAnswer {
        decision,
        scope: ApprovalScope::Once,
        message: None,
        edited_arguments: None,
    })
}

fn resume_state(world: &super::run::World, run_id: &str) -> Option<ResumeState> {
    agent::get_agent_run(&world.state.db().conn().unwrap(), run_id)
        .unwrap()
        .and_then(|run| run.resume)
        .map(|resume| resume.state)
}

fn restart(world: &super::run::World) {
    recover_on_start(world.state.db(), &world.state.agent, time::now_ms()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quit_keeps_the_waiting_approval_and_its_answer_after_the_restart_resumes_the_run() {
    let world = world(|_, request| {
        if has_tool_result(request) {
            text_answer("done")
        } else {
            call_answer(
                "call_w",
                "write_file",
                r#"{"path":"out.txt","content":"hi"}"#,
            )
        }
    });
    let workspace = TempDir::new("ws");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let _seen = watch(&world, &session);
    let started = agent_run_start(&world.state, input(&session, "write it"))
        .await
        .unwrap();
    wait_until("the approval", || {
        !world.state.agent.approvals.list().is_empty()
    })
    .await;
    agent_work_stop(&world.state).await;
    let interrupted = agent::get_agent_run(&world.state.db().conn().unwrap(), &started.run_id)
        .unwrap()
        .unwrap();
    assert_eq!(interrupted.status, AgentRunStatus::Interrupted);

    restart(&world);
    assert_eq!(
        resume_state(&world, &started.run_id),
        Some(ResumeState::Resumable)
    );
    let kept = agent_gates_restored(&world.state, Some(&session.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, PendingGateKind::Approval);
    assert_eq!(kept[0].gate_id, "call_w");
    assert!(world.state.agent.approvals.list().is_empty());

    // An answer of another kind, or for a lasting scope, does not reach the approval.
    let question = RestoredAnswer::Question(AgentQuestionAnswer {
        choices: vec![1],
        ..AgentQuestionAnswer::default()
    });
    assert!(
        agent_gate_answer(&world.state, &started.run_id, "call_w", question)
            .await
            .is_err()
    );
    let mut lasting = once(ApprovalDecision::Allow);
    if let RestoredAnswer::Approval(answer) = &mut lasting {
        answer.scope = ApprovalScope::Session;
    }
    assert!(
        agent_gate_answer(&world.state, &started.run_id, "call_w", lasting)
            .await
            .is_err()
    );

    assert!(
        agent_gate_answer(
            &world.state,
            &started.run_id,
            "call_w",
            once(ApprovalDecision::Allow)
        )
        .await
        .unwrap()
    );
    // A second answer to the same gate is stale.
    assert!(
        !agent_gate_answer(
            &world.state,
            &started.run_id,
            "call_w",
            once(ApprovalDecision::Allow)
        )
        .await
        .unwrap()
    );
    wait_until("the resumed run writes and answers", || {
        world.upstream.requests().iter().any(has_tool_result)
    })
    .await;
    assert_eq!(
        fs::read_to_string(workspace.path().join("out.txt")).unwrap(),
        "hi"
    );
    // The model was not asked to plan the call again: one request before, one after.
    wait_until("the resumed run ends", || {
        world
            .state
            .agent
            .runs
            .active_for_session(&session.id)
            .is_none()
    })
    .await;
    assert_eq!(world.upstream.requests().len(), 2);
    assert_eq!(
        resume_state(&world, &started.run_id),
        Some(ResumeState::Resumed)
    );
    assert!(
        agent_gates_restored(&world.state, Some(&session.id))
            .unwrap()
            .is_empty()
    );
}

/// Stores a run of `session` that a crash stopped while its `shell` call `c1` ran: the call is
/// marked started, its result is still the placeholder.
fn crashed_mid_command(
    world: &super::run::World,
    session: &AgentSession,
    arguments: &str,
) -> String {
    let target = session.target.clone().unwrap();
    let mut summary = initial_summary(&session.id, AgentRunKind::Main, &target);
    summary.status = AgentRunStatus::Running;
    let run_id = summary.run_id.clone();
    let user = new_message(
        &session.id,
        Some(&run_id),
        AgentRole::User,
        vec![HubPart::text("deploy it")],
    );
    let assistant = new_message(
        &session.id,
        Some(&run_id),
        AgentRole::Assistant,
        vec![HubPart::ToolCall {
            id: "c1".into(),
            name: "shell".into(),
            arguments: arguments.into(),
            signature: None,
            origin: None,
        }],
    );
    let tool = new_message(&session.id, Some(&run_id), AgentRole::Tool, Vec::new());
    let audit = AgentToolCallRecord {
        session_id: session.id.clone(),
        call_id: "c1".into(),
        run_id: run_id.clone(),
        message_id: Some(assistant.id.clone()),
        name: "shell".into(),
        class: "exec".into(),
        state: "input-available".into(),
        args_json: arguments.into(),
        risk: "medium".into(),
        decided_by: Some("mode".into()),
        decision: None,
        decided_ms: None,
        started_ms: None,
        ended_ms: None,
        exit_code: None,
        truncated: false,
        output_bytes: 0,
        spill_ref: None,
        requested_ms: None,
    };
    world
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &summary)?;
            agent::append_agent_message(tx, &user)?;
            agent::append_assistant_with_pending_results(tx, &assistant, &tool)?;
            agent::upsert_tool_call(tx, &audit)?;
            agent::mark_tool_call_started(tx, &session.id, "c1", ReplayClass::SideEffect, 1)?;
            Ok(())
        })
        .unwrap();
    run_id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_a_crash_cut_short_is_never_run_again_and_a_repeat_asks_first() {
    let arguments = r#"{"command":"touch deployed.txt"}"#;
    let world = world(move |_, request| {
        if carries_unknown(request) {
            call_answer("c2", "shell", arguments)
        } else {
            text_answer("done")
        }
    });
    let workspace = TempDir::new("ws");
    let session = chat(&world, ToolApproval::AutoReadOnly, Some(workspace.path()));
    let crashed = crashed_mid_command(&world, &session, arguments);
    restart(&world);
    assert_eq!(resume_state(&world, &crashed), Some(ResumeState::Resumable));

    let resumed = agent_run_resume(&world.state, &crashed).await.unwrap();
    // The first request of the resumed run reads the call as unknown; it was not run again.
    wait_until("the repeat's approval", || {
        !world.state.agent.approvals.list().is_empty()
    })
    .await;
    assert!(carries_unknown(&world.upstream.requests()[0]));
    assert!(!workspace.path().join("deployed.txt").exists());
    let asked = world.state.agent.approvals.list();
    assert_eq!(asked[0].call_id, "c2");
    assert_eq!(
        asked[0]
            .card
            .as_ref()
            .and_then(|card| card.why_code.as_deref()),
        Some("resume_repeat")
    );
    let stored = agent::list_agent_messages(&world.state.db().conn().unwrap(), &session.id)
        .unwrap()
        .into_iter()
        .flat_map(|message| message.parts)
        .find_map(|part| match part {
            HubPart::ToolResult {
                call_id, content, ..
            } if call_id == "c1" => Some(spanbay_llm::llm::hub::text_of(&content)),
            _ => None,
        });
    // (Inside the folder-data envelope: the chat's folder is not trusted.)
    assert!(stored.is_some_and(|text| text.contains(UNKNOWN_RESULT)));
    super::super::agent_run_stop(&world.state, &resumed.run_id);

    // A resume is taken once.
    assert!(matches!(
        agent_run_resume(&world.state, &crashed).await,
        Err(AppError::Conflict { .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_message_dismisses_the_interrupted_run_and_its_steers_go_to_the_queue() {
    let world = world(|_, request| {
        if has_tool_result(request) {
            text_answer("done")
        } else {
            call_answer(
                "call_w",
                "write_file",
                r#"{"path":"out.txt","content":"hi"}"#,
            )
        }
    });
    let workspace = TempDir::new("ws");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let started = agent_run_start(&world.state, input(&session, "write it"))
        .await
        .unwrap();
    wait_until("the approval", || {
        !world.state.agent.approvals.list().is_empty()
    })
    .await;
    // A steer the waiting run has not taken yet.
    assert!(
        agent_run_steer(
            &world.state,
            &started.run_id,
            "use b.txt",
            &[],
            Vec::new(),
            &[]
        )
        .unwrap()
    );
    agent_work_stop(&world.state).await;
    restart(&world);
    assert_eq!(
        agent::list_steers(&world.state.db().conn().unwrap(), &started.run_id)
            .unwrap()
            .len(),
        1,
        "the steer outlived the quit"
    );

    agent_run_start(&world.state, input(&session, "something else"))
        .await
        .unwrap();
    assert_eq!(
        resume_state(&world, &started.run_id),
        Some(ResumeState::Dismissed)
    );
    assert!(
        agent_gates_restored(&world.state, Some(&session.id))
            .unwrap()
            .is_empty()
    );
    let queued = agent::list_queue(&world.state.db().conn().unwrap(), &session.id).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(
        spanbay_llm::llm::hub::text_of(&queued[0].parts),
        "use b.txt"
    );
    assert!(
        !agent_run_dismiss(&world.state, &started.run_id)
            .await
            .unwrap()
    );
}

/// A board whose one node a quit interrupted after its first file write, while it waited for the
/// approval of its second, restarted: the node's run and its chat.
async fn interrupted_writer() -> (super::run::World, TempDir, AgentSession, String) {
    let world = world(|_, request| {
        let all = request.body["messages"].to_string();
        if !super::upstream::is_subagent(request) || all.contains("Previous attempt") {
            return text_answer("done");
        }
        if has_tool_result(request) {
            call_answer("tc_b", "write_file", r#"{"path":"b.txt","content":"two"}"#)
        } else {
            call_answer(
                "tc_a",
                "write_file",
                r#"{"path":"a.txt","content":"one\n"}"#,
            )
        }
    });
    let workspace = TempDir::new("ws");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let draft: spanbay_model::agent::board::BoardDraft = serde_json::from_value(serde_json::json!({
        "title": "Work", "origin": "auto",
        "stages": [{"title": "S", "tasks": [
            {"key": "w", "title": "Writer", "function": "implementer", "writes": ["a.txt", "b.txt"]}
        ]}]
    }))
    .unwrap();
    super::super::board_scheduler::replace_and_start(&world.state, &session.id, draft)
        .await
        .unwrap();
    wait_until("the first write's approval", || pending(&world, "tc_a")).await;
    let node_run = world.state.agent.approvals.list()[0].run_id.clone();
    assert!(
        super::run::answer(
            &world.state,
            &node_run,
            "tc_a",
            ApprovalDecision::Allow,
            ApprovalScope::Once,
            None,
            None,
        )
        .unwrap()
    );
    wait_until("the second write's approval", || pending(&world, "tc_b")).await;
    agent_work_stop(&world.state).await;
    restart(&world);
    assert_eq!(
        resume_state(&world, &node_run),
        Some(ResumeState::Resumable)
    );
    (world, workspace, session, node_run)
}

/// Whether call `call` waits for its approval.
fn pending(world: &super::run::World, call: &str) -> bool {
    world
        .state
        .agent
        .approvals
        .list()
        .iter()
        .any(|approval| approval.call_id == call)
}

/// When the board goes on, the interrupted node goes on in its own chat: the write it waited
/// for asks again there and no fresh attempt starts.
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_node_goes_on_in_its_own_chat_when_the_board_resumes() {
    let (world, _workspace, session, node_run) = interrupted_writer().await;
    let old_chat = agent::get_agent_run(&world.state.db().conn().unwrap(), &node_run)
        .unwrap()
        .unwrap()
        .session_id;
    assert!(
        super::super::agent_board_resume(&world.state, &session.id)
            .await
            .unwrap()
    );
    wait_until("the second write asks again", || pending(&world, "tc_b")).await;
    let asked = world.state.agent.approvals.list();
    assert_eq!(asked[0].session_id, old_chat);
    assert_ne!(asked[0].run_id, node_run);
    assert_eq!(resume_state(&world, &node_run), Some(ResumeState::Resumed));
    assert!(!world.upstream.requests().iter().any(|request| {
        request.body["messages"]
            .to_string()
            .contains("Previous attempt")
    }));
}

/// A node whose interrupted run cannot be resumed (here: a newer build's format) starts afresh
/// when the board goes on, and its brief carries what the interrupted attempt changed.
#[tokio::test(flavor = "multi_thread")]
async fn an_unresumable_node_starts_afresh_with_the_interrupted_attempts_facts() {
    let (world, _workspace, session, node_run) = interrupted_writer().await;
    world
        .state
        .db()
        .write(|tx| {
            agent::switch_resume_state(
                tx,
                &node_run,
                ResumeState::Resumable,
                ResumeState::Unresumable,
                Some("format"),
            )
        })
        .unwrap();
    assert!(
        super::super::agent_board_resume(&world.state, &session.id)
            .await
            .unwrap()
    );
    wait_until("the fresh attempt", || {
        world.upstream.requests().iter().any(|request| {
            request.body["messages"]
                .to_string()
                .contains("Previous attempt")
        })
    })
    .await;
    let fresh = world
        .upstream
        .requests()
        .into_iter()
        .find(|request| {
            request.body["messages"]
                .to_string()
                .contains("Previous attempt")
        })
        .unwrap();
    let brief = super::upstream::last_user_text(&fresh);
    assert!(
        brief.contains("<node_facts source=\"previous_attempt\""),
        "{brief}"
    );
    assert!(brief.contains("a.txt (create +1 -0)"), "{brief}");
    assert!(!brief.contains("b.txt ("), "{brief}");
    assert!(brief.ends_with("of what you did and found."), "{brief}");
}

/// Dropping an interrupted run drops its interrupted `task` sub-agents too: none of their kept
/// gates is left waiting for an answer that could resume nothing.
#[tokio::test(flavor = "multi_thread")]
async fn dismissing_a_run_leaves_no_restored_gate_of_its_sub_agents() {
    let world = world(|_, _| text_answer("unused"));
    let session = chat(&world, ToolApproval::Ask, None);
    let target = session.target.clone().unwrap();
    let mut parent = initial_summary(&session.id, AgentRunKind::Main, &target);
    parent.status = AgentRunStatus::Interrupted;
    let mut child = initial_summary(&session.id, AgentRunKind::Subagent, &target);
    child.status = AgentRunStatus::Interrupted;
    child.parent_run_id = Some(parent.run_id.clone());
    let gate = spanbay_model::agent::resume::PendingGate {
        run_id: child.run_id.clone(),
        gate_id: "c1".to_owned(),
        session_id: session.id.clone(),
        call_id: Some("c1".to_owned()),
        kind: PendingGateKind::Approval,
        payload: serde_json::json!({}),
        card_digest: String::new(),
        status: spanbay_model::agent::resume::PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    };
    world
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            for run in [&parent, &child] {
                agent::insert_agent_run(tx, run)?;
                agent::switch_resume_state(
                    tx,
                    &run.run_id,
                    ResumeState::None,
                    ResumeState::Resumable,
                    None,
                )?;
            }
            agent::open_pending_gate(tx, &gate)
        })
        .unwrap();
    assert_eq!(agent_gates_restored(&world.state, None).unwrap().len(), 1);

    assert!(
        agent_run_dismiss(&world.state, &parent.run_id)
            .await
            .unwrap()
    );
    assert!(agent_gates_restored(&world.state, None).unwrap().is_empty());
    assert_eq!(
        resume_state(&world, &child.run_id),
        Some(ResumeState::Dismissed)
    );
}

/// Skipping a board node whose run a restart interrupted drops that run: the approval it kept
/// is no longer listed.
#[tokio::test(flavor = "multi_thread")]
async fn skipping_an_interrupted_node_leaves_no_stale_restored_gate() {
    let (world, _workspace, session, node_run) = interrupted_writer().await;
    let kept = agent_gates_restored(&world.state, Some(&session.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].run_id, node_run);
    let board = super::super::agent_board_get(&world.state, &session.id)
        .unwrap()
        .unwrap()
        .board;
    super::super::agent_board_node_skip(&world.state, &session.id, &board.stages[0].tasks[0].id)
        .await
        .unwrap();
    assert!(
        agent_gates_restored(&world.state, Some(&session.id))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        resume_state(&world, &node_run),
        Some(ResumeState::Dismissed)
    );
}

/// What a run has used is stored as it goes, not only when it ends: a crash while it waits keeps
/// the tokens its model call used for the resume to go on counting from.
#[tokio::test(flavor = "multi_thread")]
async fn a_runs_usage_is_stored_before_it_ends() {
    let world = world(|_, request| {
        if has_tool_result(request) {
            text_answer("done")
        } else {
            call_answer(
                "call_w",
                "write_file",
                r#"{"path":"out.txt","content":"hi"}"#,
            )
        }
    });
    let workspace = TempDir::new("ws");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let _seen = watch(&world, &session);
    let started = agent_run_start(&world.state, input(&session, "write it"))
        .await
        .unwrap();
    wait_until("the approval", || {
        !world.state.agent.approvals.list().is_empty()
    })
    .await;
    // The app dies here: nothing ends the run, so only what was stored on the way survives.
    let (counters, _) = agent::run_counters(&world.state.db().conn().unwrap(), &started.run_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        counters.tokens, 18,
        "the fake upstream reports 11 + 7 tokens"
    );
    super::super::agent_run_stop(&world.state, &started.run_id);
}

/// Helper: inserts a crashed running `Main` run whose single tool call `call_id` was marked
/// started under `replay`, leaving the placeholder result intact.
fn crashed_mid_call(
    world: &super::run::World,
    session: &AgentSession,
    call_id: &str,
    tool_name: &str,
    class: &str,
    arguments: &str,
    replay: ReplayClass,
) -> String {
    let target = session.target.clone().unwrap();
    let mut summary = initial_summary(&session.id, AgentRunKind::Main, &target);
    summary.status = AgentRunStatus::Running;
    let run_id = summary.run_id.clone();
    let user = new_message(
        &session.id,
        Some(&run_id),
        AgentRole::User,
        vec![HubPart::text("do it")],
    );
    let assistant = new_message(
        &session.id,
        Some(&run_id),
        AgentRole::Assistant,
        vec![HubPart::ToolCall {
            id: call_id.into(),
            name: tool_name.into(),
            arguments: arguments.into(),
            signature: None,
            origin: None,
        }],
    );
    let tool = new_message(&session.id, Some(&run_id), AgentRole::Tool, Vec::new());
    let audit = AgentToolCallRecord {
        session_id: session.id.clone(),
        call_id: call_id.into(),
        run_id: run_id.clone(),
        message_id: Some(assistant.id.clone()),
        name: tool_name.into(),
        class: class.into(),
        state: "input-available".into(),
        args_json: arguments.into(),
        risk: "medium".into(),
        decided_by: Some("mode".into()),
        decision: None,
        decided_ms: None,
        started_ms: None,
        ended_ms: None,
        exit_code: None,
        truncated: false,
        output_bytes: 0,
        spill_ref: None,
        requested_ms: None,
    };
    world
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &summary)?;
            agent::append_agent_message(tx, &user)?;
            agent::append_assistant_with_pending_results(tx, &assistant, &tool)?;
            agent::upsert_tool_call(tx, &audit)?;
            agent::mark_tool_call_started(tx, &session.id, call_id, replay, 1)?;
            Ok(())
        })
        .unwrap();
    run_id
}

/// R1 -> R2 -> R3: a gate interrupted again during R2's intro is still found and answered on R3,
/// and repeat-ask protection for an unknown call survives even when R2 already settled it and R3
/// has no pending intro calls.
#[tokio::test(flavor = "multi_thread")]
async fn second_resume_preserves_intro_gate_answers_and_settled_unknown_repeat_protection() {
    // Part 1: R1 quit while waiting on write_file approval -> R2 resumed (no answer yet) ->
    // R2 re-opened the approval in intro -> quit again -> R3 answered on R2's gate -> writes file!
    let world1 = world(|_, request| {
        if has_tool_result(request) {
            text_answer("done")
        } else {
            call_answer(
                "call_chain",
                "write_file",
                r#"{"path":"chain.txt","content":"third-try"}"#,
            )
        }
    });
    let ws1 = TempDir::new("chain1");
    let s1 = chat(&world1, ToolApproval::Ask, Some(ws1.path()));
    let r1 = agent_run_start(&world1.state, input(&s1, "write"))
        .await
        .unwrap();
    wait_until("r1 approval", || pending(&world1, "call_chain")).await;
    agent_work_stop(&world1.state).await;
    restart(&world1);

    // Resume without answering the kept gate: R2 opens a fresh approval during intro.
    let r2 = agent_run_resume(&world1.state, &r1.run_id).await.unwrap();
    wait_until("r2 intro approval", || pending(&world1, "call_chain")).await;
    agent_work_stop(&world1.state).await;
    restart(&world1);
    assert_eq!(
        resume_state(&world1, &r2.run_id),
        Some(ResumeState::Resumable)
    );

    // Now answer R2's kept gate: R3 must locate R1's tool message through the resume chain,
    // consume the answer without re-asking, and write chain.txt.
    assert!(
        agent_gate_answer(
            &world1.state,
            &r2.run_id,
            "call_chain",
            once(ApprovalDecision::Allow),
        )
        .await
        .unwrap()
    );
    wait_until("r3 completes", || {
        world1.state.agent.runs.active_for_session(&s1.id).is_none()
    })
    .await;
    assert_eq!(
        fs::read_to_string(ws1.path().join("chain.txt")).unwrap(),
        "third-try"
    );
    assert_eq!(world1.upstream.requests().len(), 2);

    // Part 2: R1 crashed mid-shell -> R2 settles c1 as Unknown (placeholder gone!), runs a step
    // that hits a token cost pause, then quits -> R3 resumes with NO pending intro calls at all
    // and must still force `resume_repeat` when the model repeats c1.
    let cmd = r#"{"command":"touch repeated.txt"}"#;
    let step = Arc::new(AtomicUsize::new(0));
    let step_c = Arc::clone(&step);
    let world2 = world(move |_, request| {
        let n = step_c.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            // R2's first step after settling c1 as Unknown: plain read so R2 advances cleanly
            // and hits the token pause before its next step (leaving zero pending tool calls).
            call_answer("c_read", "read_file", r#"{"path":"note.txt"}"#)
        } else if carries_unknown(request) {
            call_answer("c_repeat", "shell", cmd)
        } else {
            text_answer("done")
        }
    });
    let ws2 = TempDir::new("chain2");
    fs::write(ws2.path().join("note.txt"), "hello").unwrap();
    let s2 = chat(&world2, ToolApproval::AutoAll, Some(ws2.path()));
    let crashed = crashed_mid_command(&world2, &s2, cmd);
    // Pre-seed R1's token counter near the 1000-token cap so R2 pauses right after its first step.
    world2
        .state
        .db()
        .write(|tx| {
            agent::set_run_counters(
                tx,
                &crashed,
                &RunCounters {
                    tokens: 995,
                    ..RunCounters::default()
                },
            )
        })
        .unwrap();
    settings_update(
        &world2.state,
        SettingsSection::Ai,
        &json!({"agent": {"max_run_tokens": 1000}}),
    )
    .unwrap();
    restart(&world2);

    let r2 = agent_run_resume(&world2.state, &crashed).await.unwrap();
    wait_until("r2 token pause after settling c1", || {
        world2
            .state
            .agent
            .gates
            .open_gate(&r2.run_id, GateKind::Cost)
            .is_some()
    })
    .await;
    agent_work_stop(&world2.state).await;
    restart(&world2);
    // Re-enable Full access after restart so `resume_repeat` is the sole reason the repeat asks.
    let mut full2 = agent::get_agent_session(&world2.state.db().conn().unwrap(), &s2.id)
        .unwrap()
        .unwrap();
    full2.permission_mode = ToolApproval::AutoAll;
    world2
        .state
        .db()
        .write(|tx| agent::save_agent_session(tx, &full2))
        .unwrap();
    // R1's c1 and R2's c_read are both already settled; R3 has ZERO pending intro calls.
    let kept = agent_gates_restored(&world2.state, Some(&s2.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, PendingGateKind::Cost);
    assert!(
        agent_gate_answer(
            &world2.state,
            &r2.run_id,
            &kept[0].gate_id,
            RestoredAnswer::Cost { proceed: true },
        )
        .await
        .unwrap()
    );
    wait_until(
        "r3 forces resume_repeat even in AutoAll with no pending intro",
        || pending(&world2, "c_repeat"),
    )
    .await;
    let asked = world2.state.agent.approvals.list();
    assert_eq!(
        asked[0]
            .card
            .as_ref()
            .and_then(|card| card.why_code.as_deref()),
        Some("resume_repeat")
    );
    assert!(!ws2.path().join("repeated.txt").exists());
    agent_run_stop(&world2.state, &asked[0].run_id);
}

/// Clean app quit during a `task` sub-agent preserves the parent placeholder and resumes the
/// original child when the child's kept gate is answered; an explicit Stop settles as Cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn clean_quit_during_delegated_task_resumes_child_while_explicit_stop_cancels() {
    let handler = |_: usize, request: &Recorded| {
        if is_subagent(request) {
            if has_tool_result(request) {
                text_answer("child finished")
            } else {
                call_answer(
                    "child_w",
                    "write_file",
                    r#"{"path":"sub.txt","content":"from-child"}"#,
                )
            }
        } else if has_tool_result(request) {
            text_answer("parent finished")
        } else {
            call_answer(
                "parent_task",
                "task",
                &json!({
                    "description": "Write sub file",
                    "prompt": "write sub.txt",
                    "kind": "general"
                })
                .to_string(),
            )
        }
    };

    // Clean quit path: placeholder + child gate survive; answering resumes the SAME child chat.
    let world_quit = world(handler);
    let ws_quit = TempDir::new("sub-quit");
    let s_quit = chat(&world_quit, ToolApproval::Ask, Some(ws_quit.path()));
    let parent_started = agent_run_start(&world_quit.state, input(&s_quit, "delegate"))
        .await
        .unwrap();
    wait_until("child approval", || pending(&world_quit, "child_w")).await;
    let original_child_chat = world_quit.state.agent.approvals.list()[0]
        .session_id
        .clone();
    let original_child_run = world_quit.state.agent.approvals.list()[0].run_id.clone();

    agent_work_stop(&world_quit.state).await;
    restart(&world_quit);
    assert_eq!(
        resume_state(&world_quit, &parent_started.run_id),
        Some(ResumeState::Resumable)
    );
    assert_eq!(
        resume_state(&world_quit, &original_child_run),
        Some(ResumeState::Resumable)
    );
    let kept = agent_gates_restored(&world_quit.state, Some(&s_quit.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].run_id, original_child_run);
    assert_eq!(kept[0].gate_id, "child_w");

    assert!(
        agent_gate_answer(
            &world_quit.state,
            &original_child_run,
            "child_w",
            once(ApprovalDecision::Allow),
        )
        .await
        .unwrap()
    );
    wait_until("resumed parent and child finish", || {
        world_quit
            .state
            .agent
            .runs
            .active_for_session(&s_quit.id)
            .is_none()
    })
    .await;
    assert_eq!(
        fs::read_to_string(ws_quit.path().join("sub.txt")).unwrap(),
        "from-child"
    );
    // Original child run was resumed rather than spawning a second child chat.
    assert_eq!(
        resume_state(&world_quit, &original_child_run),
        Some(ResumeState::Resumed)
    );
    let child_runs = agent::list_agent_runs(
        &world_quit.state.db().conn().unwrap(),
        Some(&original_child_chat),
        false,
        10,
    )
    .unwrap();
    assert_eq!(child_runs.len(), 2);
    assert!(
        agent_gates_restored(&world_quit.state, Some(&s_quit.id))
            .unwrap()
            .is_empty()
    );

    // Explicit Stop path: stays Cancelled, no kept gates, child not resumable.
    let world_stop = world(handler);
    let ws_stop = TempDir::new("sub-stop");
    let s_stop = chat(&world_stop, ToolApproval::Ask, Some(ws_stop.path()));
    let started = agent_run_start(&world_stop.state, input(&s_stop, "delegate"))
        .await
        .unwrap();
    wait_until("child approval before explicit stop", || {
        pending(&world_stop, "child_w")
    })
    .await;
    agent_run_stop(&world_stop.state, &started.run_id);
    wait_until("stopped parent ends", || {
        world_stop
            .state
            .agent
            .runs
            .active_for_session(&s_stop.id)
            .is_none()
    })
    .await;
    let stopped = agent::get_agent_run(&world_stop.state.db().conn().unwrap(), &started.run_id)
        .unwrap()
        .unwrap();
    assert_eq!(stopped.status, AgentRunStatus::Cancelled);
    assert!(
        agent_gates_restored(&world_stop.state, Some(&s_stop.id))
            .unwrap()
            .is_empty()
    );
    assert!(!ws_stop.path().join("sub.txt").exists());
}

/// An unresumable main parent cascades to its sub-agents at startup; a resumed parent that ends
/// without taking up an ancestor's child dismisses that child; and answering a child gate whose
/// parent was already resumed once routes through the chain to the current resumable parent.
#[tokio::test(flavor = "multi_thread")]
async fn parent_chain_governs_child_resumability_cleanup_and_gate_routing() {
    // Part 1: Unresumable parent (MAX_RESUMES reached) marks child unresumable and deletes its gate.
    let world1 = world(|_, _| text_answer("unused"));
    let s1 = chat(&world1, ToolApproval::Ask, None);
    let target = s1.target.clone().unwrap();
    let mut parent = initial_summary(&s1.id, AgentRunKind::Main, &target);
    parent.status = AgentRunStatus::Running;
    parent.started_at_ms = 100;
    let child_s1 =
        super::super::subagent::child_session(&s1, "Child 1", &target, &parent.run_id, 101);
    let mut child = initial_summary(&child_s1.id, AgentRunKind::Subagent, &target);
    child.status = AgentRunStatus::Running;
    child.parent_run_id = Some(parent.run_id.clone());
    child.started_at_ms = 101;
    let child_gate = PendingGate {
        run_id: child.run_id.clone(),
        gate_id: "cg1".to_owned(),
        session_id: child_s1.id.clone(),
        call_id: Some("cg1".to_owned()),
        kind: PendingGateKind::Approval,
        payload: json!({}),
        card_digest: String::new(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    };
    world1
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &parent)?;
            agent::set_run_counters(
                tx,
                &parent.run_id,
                &RunCounters {
                    resumes: MAX_RESUMES,
                    ..RunCounters::default()
                },
            )?;
            agent::save_agent_session(tx, &child_s1)?;
            agent::insert_agent_run(tx, &child)?;
            agent::open_pending_gate(tx, &child_gate)?;
            Ok(())
        })
        .unwrap();
    restart(&world1);
    assert_eq!(
        resume_state(&world1, &parent.run_id),
        Some(ResumeState::Unresumable)
    );
    assert_eq!(
        resume_state(&world1, &child.run_id),
        Some(ResumeState::Unresumable)
    );
    assert!(
        agent_gates_restored(&world1.state, Some(&s1.id))
            .unwrap()
            .is_empty()
    );

    // Part 2: R1 -> R2 (resumed parent) ends without taking up R1's resumable child S1:
    // `finish` must dismiss S1 and delete S1's gate.
    let world2 = world(|_, _| text_answer("done without child"));
    let s2 = chat(&world2, ToolApproval::Ask, None);
    let target2 = s2.target.clone().unwrap();
    let mut r1 = initial_summary(&s2.id, AgentRunKind::Main, &target2);
    r1.status = AgentRunStatus::Interrupted;
    r1.started_at_ms = 200;
    let child_s2 = super::super::subagent::child_session(&s2, "Child 2", &target2, &r1.run_id, 201);
    let mut s_child = initial_summary(&child_s2.id, AgentRunKind::Subagent, &target2);
    s_child.status = AgentRunStatus::Interrupted;
    s_child.parent_run_id = Some(r1.run_id.clone());
    s_child.started_at_ms = 201;
    let orphan_gate = PendingGate {
        run_id: s_child.run_id.clone(),
        gate_id: "cg2".to_owned(),
        session_id: child_s2.id.clone(),
        call_id: Some("cg2".to_owned()),
        kind: PendingGateKind::Approval,
        payload: json!({}),
        card_digest: String::new(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    };
    let user = new_message(
        &s2.id,
        Some(&r1.run_id),
        AgentRole::User,
        vec![HubPart::text("hello")],
    );
    world2
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &r1)?;
            agent::append_agent_message(tx, &user)?;
            agent::switch_resume_state(
                tx,
                &r1.run_id,
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::save_agent_session(tx, &child_s2)?;
            agent::insert_agent_run(tx, &s_child)?;
            agent::switch_resume_state(
                tx,
                &s_child.run_id,
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::open_pending_gate(tx, &orphan_gate)?;
            Ok(())
        })
        .unwrap();
    agent_run_resume(&world2.state, &r1.run_id).await.unwrap();
    wait_until("r2 finishes without taking up s_child", || {
        world2.state.agent.runs.active_for_session(&s2.id).is_none()
    })
    .await;
    assert_eq!(
        resume_state(&world2, &s_child.run_id),
        Some(ResumeState::Dismissed)
    );
    assert!(
        agent_gates_restored(&world2.state, Some(&s2.id))
            .unwrap()
            .is_empty()
    );

    // Part 3: R1 was already resumed by R2 (interrupted before reaching S1). Answering S1's gate
    // must follow the chain from R1 -> R2 and resume R2 instead of failing Conflict on R1.
    let world3 = world(|_, _| text_answer("resumed via chain"));
    let s3 = chat(&world3, ToolApproval::Ask, None);
    let target3 = s3.target.clone().unwrap();
    let mut p1 = initial_summary(&s3.id, AgentRunKind::Main, &target3);
    p1.status = AgentRunStatus::Interrupted;
    p1.started_at_ms = 300;
    let mut p2 = initial_summary(&s3.id, AgentRunKind::Main, &target3);
    p2.status = AgentRunStatus::Interrupted;
    p2.started_at_ms = 320;
    let child_s3 = super::super::subagent::child_session(&s3, "Child 3", &target3, &p1.run_id, 310);
    let mut c1 = initial_summary(&child_s3.id, AgentRunKind::Subagent, &target3);
    c1.status = AgentRunStatus::Interrupted;
    c1.parent_run_id = Some(p1.run_id.clone());
    c1.started_at_ms = 310;
    let c_gate = PendingGate {
        run_id: c1.run_id.clone(),
        gate_id: "cg3".to_owned(),
        session_id: child_s3.id.clone(),
        call_id: Some("cg3".to_owned()),
        kind: PendingGateKind::Approval,
        payload: json!({}),
        card_digest: String::new(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    };
    let u3 = new_message(
        &s3.id,
        Some(&p1.run_id),
        AgentRole::User,
        vec![HubPart::text("hi")],
    );
    world3
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &p1)?;
            agent::append_agent_message(tx, &u3)?;
            agent::switch_resume_state(
                tx,
                &p1.run_id,
                ResumeState::None,
                ResumeState::Resumed,
                None,
            )?;
            agent::insert_agent_run(tx, &p2)?;
            agent::resume_from(tx, &p2.run_id, &p1.run_id, &RunCounters::default())?;
            agent::switch_resume_state(
                tx,
                &p2.run_id,
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::save_agent_session(tx, &child_s3)?;
            agent::insert_agent_run(tx, &c1)?;
            agent::switch_resume_state(
                tx,
                &c1.run_id,
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::open_pending_gate(tx, &c_gate)?;
            Ok(())
        })
        .unwrap();
    assert!(
        agent_gate_answer(
            &world3.state,
            &c1.run_id,
            "cg3",
            once(ApprovalDecision::Allow),
        )
        .await
        .unwrap()
    );
    wait_until("p2 resumed via child gate", || {
        world3.state.agent.runs.active_for_session(&s3.id).is_none()
    })
    .await;
    assert_eq!(
        resume_state(&world3, &p2.run_id),
        Some(ResumeState::Resumed)
    );
}

/// When a `task` child already finished (completed or hit a limit) before the parent crashed,
/// resuming the parent reuses the child's stored report and facts instead of re-running it.
#[tokio::test(flavor = "multi_thread")]
async fn completed_or_partial_child_reuses_stored_report_and_facts_without_rerunning() {
    for (child_status, stop_reason, expect_partial) in [
        (AgentRunStatus::Completed, Some("completed"), false),
        (AgentRunStatus::Completed, Some("max_iterations"), true),
    ] {
        let world = world(|_, request| {
            assert!(
                !is_subagent(request),
                "a finished child must never be invoked again on parent resume"
            );
            text_answer("parent used cached child report")
        });
        let workspace = TempDir::new("done-child");
        let parent_session = chat(&world, ToolApproval::AutoReadOnly, Some(workspace.path()));
        let target = parent_session.target.clone().unwrap();
        let mut parent = initial_summary(&parent_session.id, AgentRunKind::Main, &target);
        parent.status = AgentRunStatus::Running;

        let mut child_session = super::super::subagent::child_session(
            &parent_session,
            "Worker",
            &target,
            &parent.run_id,
            1,
        );
        child_session.id = format!("as_child_{expect_partial}");
        let mut child_run = initial_summary(&child_session.id, AgentRunKind::Subagent, &target);
        child_run.parent_run_id = Some(parent.run_id.clone());
        child_run.parent_call_id = Some("c_task".to_owned());
        child_run.status = child_status;
        child_run.stop_reason = stop_reason.map(str::to_owned);

        let task_args = json!({
            "description": "Worker",
            "prompt": "do expensive side effect once",
            "kind": "general"
        })
        .to_string();
        let parent_user = new_message(
            &parent_session.id,
            Some(&parent.run_id),
            AgentRole::User,
            vec![HubPart::text("delegate")],
        );
        let parent_assistant = new_message(
            &parent_session.id,
            Some(&parent.run_id),
            AgentRole::Assistant,
            vec![HubPart::ToolCall {
                id: "c_task".into(),
                name: "task".into(),
                arguments: task_args.clone(),
                signature: None,
                origin: None,
            }],
        );
        let parent_tool = new_message(
            &parent_session.id,
            Some(&parent.run_id),
            AgentRole::Tool,
            Vec::new(),
        );
        let parent_audit = AgentToolCallRecord {
            session_id: parent_session.id.clone(),
            call_id: "c_task".into(),
            run_id: parent.run_id.clone(),
            message_id: Some(parent_assistant.id.clone()),
            name: "task".into(),
            class: "internal".into(),
            state: "input-available".into(),
            args_json: task_args,
            risk: "low".into(),
            decided_by: Some("mode".into()),
            decision: None,
            decided_ms: None,
            started_ms: None,
            ended_ms: None,
            exit_code: None,
            truncated: false,
            output_bytes: 0,
            spill_ref: None,
            requested_ms: None,
        };
        let child_user = new_message(
            &child_session.id,
            Some(&child_run.run_id),
            AgentRole::User,
            vec![HubPart::text("do expensive side effect once")],
        );
        let child_answer = new_message(
            &child_session.id,
            Some(&child_run.run_id),
            AgentRole::Assistant,
            vec![HubPart::text("computed child result")],
        );
        let child_change = FileChange {
            id: format!("fc_child_{expect_partial}"),
            session_id: child_session.id.clone(),
            run_id: child_run.run_id.clone(),
            call_id: "cw1".into(),
            path: "child_created.rs".into(),
            folder: Some(workspace.path().to_string_lossy().into_owned()),
            kind: FileChangeKind::Create,
            before_sha256: None,
            after_sha256: Some("sha".into()),
            added: 7,
            removed: 0,
            status: FileChangeStatus::Pending,
            created_at_ms: 2,
        };

        world
            .state
            .db()
            .write(|tx| -> Result<(), spanbay_store::StorageError> {
                agent::insert_agent_run(tx, &parent)?;
                agent::append_agent_message(tx, &parent_user)?;
                agent::append_assistant_with_pending_results(tx, &parent_assistant, &parent_tool)?;
                agent::upsert_tool_call(tx, &parent_audit)?;
                agent::mark_tool_call_started(
                    tx,
                    &parent_session.id,
                    "c_task",
                    ReplayClass::Delegated,
                    1,
                )?;
                agent::save_agent_session(tx, &child_session)?;
                agent::insert_agent_run(tx, &child_run)?;
                agent::append_agent_message(tx, &child_user)?;
                agent::append_agent_message(tx, &child_answer)?;
                agent::insert_file_change(tx, &child_change)?;
                Ok(())
            })
            .unwrap();
        restart(&world);

        agent_run_resume(&world.state, &parent.run_id)
            .await
            .unwrap();
        wait_until("parent finishes with cached child report", || {
            world
                .state
                .agent
                .runs
                .active_for_session(&parent_session.id)
                .is_none()
        })
        .await;
        // Only the parent's single model call ran; child chat kept its original 2 messages.
        assert_eq!(world.upstream.requests().len(), 1);
        let tool_content = world.upstream.requests()[0].body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .and_then(|m| m["content"].as_str())
            .unwrap()
            .to_owned();
        assert!(
            tool_content.contains("computed child result"),
            "{tool_content}"
        );
        assert!(
            tool_content.contains("child_created.rs (create +7 -0)"),
            "{tool_content}"
        );
        assert!(
            tool_content.contains("<external_data source=\"task\""),
            "{tool_content}"
        );
        if expect_partial {
            assert!(
                tool_content.contains("it reached its step limit"),
                "{tool_content}"
            );
        }
        let child_msgs =
            agent::list_agent_messages(&world.state.db().conn().unwrap(), &child_session.id)
                .unwrap();
        assert_eq!(child_msgs.len(), 2, "original prompt must not be appended");
    }
}

/// Two concurrent steers (both `agent_run_steer` and `agent_queue_steer`) racing with `finish`
/// never lose or duplicate a message, and a refused steer preserves the user's draft.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_steers_and_queue_steers_during_finish_deliver_exactly_once() {
    let world = world(|_, _| text_answer("unused"));
    let session = chat(&world, ToolApproval::Ask, None);
    let target = session.target.clone().unwrap();

    // 1. Exact post-push_steer / post-release_steers race: `forget_steer` returns Some(false).
    let mut s1 = initial_summary(&session.id, AgentRunKind::Main, &target);
    s1.status = AgentRunStatus::Running;
    let r1 = ActiveRun::new(s1, CancelToken::new());
    world.state.agent.runs.register(&r1).unwrap();
    world
        .state
        .db()
        .write(|tx| agent::insert_agent_run(tx, &r1.summary()))
        .unwrap();
    let stored_id = store_steer(
        &world.state,
        &r1,
        &spanbay_model::agent::QueuedContent {
            parts: vec![HubPart::text("raced-steer")],
            skills: Vec::new(),
            contexts: Vec::new(),
            board_mode: BoardMode::Auto,
        },
    )
    .unwrap();
    finish(&world.state, &r1, Err(AppError::cancelled())).await;
    assert_eq!(forget_steer(&world.state, &stored_id), Some(false));
    let q1 = agent::list_queue(&world.state.db().conn().unwrap(), &session.id).unwrap();
    assert_eq!(q1.len(), 1);
    assert_eq!(spanbay_llm::llm::hub::text_of(&q1[0].parts), "raced-steer");
    world
        .state
        .db()
        .write(|tx| agent::clear_queue(tx, &session.id))
        .unwrap();

    // 2. Two concurrent `agent_run_steer` calls racing with `finish`: each accepted steer appears
    // once in the queue and each refused steer appears zero times (draft preserved).
    let mut s2 = initial_summary(&session.id, AgentRunKind::Main, &target);
    s2.status = AgentRunStatus::Running;
    let r2 = ActiveRun::new(s2, CancelToken::new());
    world.state.agent.runs.register(&r2).unwrap();
    world
        .state
        .db()
        .write(|tx| agent::insert_agent_run(tx, &r2.summary()))
        .unwrap();
    let barrier = Arc::new(tokio::sync::Barrier::new(3));
    let (st_a, st_b, st_f) = (
        world.state.clone(),
        world.state.clone(),
        world.state.clone(),
    );
    let (b_a, b_b, b_f) = (
        Arc::clone(&barrier),
        Arc::clone(&barrier),
        Arc::clone(&barrier),
    );
    let (id_a, id_b) = (r2.run_id.clone(), r2.run_id.clone());
    let r2_finish = Arc::clone(&r2);
    let t_a = tokio::spawn(async move {
        b_a.wait().await;
        tokio::task::spawn_blocking(move || {
            agent_run_steer(&st_a, &id_a, "steer-alpha", &[], Vec::new(), &[])
        })
        .await
        .unwrap()
        .unwrap()
    });
    let t_b = tokio::spawn(async move {
        b_b.wait().await;
        tokio::task::spawn_blocking(move || {
            agent_run_steer(&st_b, &id_b, "steer-beta", &[], Vec::new(), &[])
        })
        .await
        .unwrap()
        .unwrap()
    });
    let t_f = tokio::spawn(async move {
        b_f.wait().await;
        finish(&st_f, &r2_finish, Err(AppError::cancelled())).await;
    });
    let (ok_a, ok_b, _) = tokio::join!(t_a, t_b, t_f);
    let (ok_a, ok_b) = (ok_a.unwrap(), ok_b.unwrap());
    let texts: Vec<String> = agent::list_queue(&world.state.db().conn().unwrap(), &session.id)
        .unwrap()
        .into_iter()
        .map(|q| spanbay_llm::llm::hub::text_of(&q.parts))
        .collect();
    assert_eq!(
        texts.iter().filter(|t| *t == "steer-alpha").count(),
        usize::from(ok_a),
        "alpha accepted={ok_a}, queue={texts:?}"
    );
    assert_eq!(
        texts.iter().filter(|t| *t == "steer-beta").count(),
        usize::from(ok_b),
        "beta accepted={ok_b}, queue={texts:?}"
    );
    world
        .state
        .db()
        .write(|tx| agent::clear_queue(tx, &session.id))
        .unwrap();

    // 3. Two concurrent `agent_queue_steer` calls racing with `finish`: both queued turns survive
    // exactly once in the queue, never duplicated by `requeue_front`.
    let mut s3 = initial_summary(&session.id, AgentRunKind::Main, &target);
    s3.status = AgentRunStatus::Running;
    let r3 = ActiveRun::new(s3, CancelToken::new());
    world.state.agent.runs.register(&r3).unwrap();
    world
        .state
        .db()
        .write(|tx| agent::insert_agent_run(tx, &r3.summary()))
        .unwrap();
    let q = agent_queue_add(
        &world.state,
        &session.id,
        vec![HubPart::text("q-one")],
        Vec::new(),
        &[],
        BoardMode::Auto,
    )
    .await
    .unwrap();
    let q_two = agent_queue_add(
        &world.state,
        &session.id,
        vec![HubPart::text("q-two")],
        Vec::new(),
        &[],
        BoardMode::Auto,
    )
    .await
    .unwrap();
    let (qid1, qid2) = (q[0].id.clone(), q_two[1].id.clone());
    let q_barrier = Arc::new(tokio::sync::Barrier::new(3));
    let (qs1, qs2, qsf) = (
        world.state.clone(),
        world.state.clone(),
        world.state.clone(),
    );
    let (qb1, qb2, qbf) = (
        Arc::clone(&q_barrier),
        Arc::clone(&q_barrier),
        Arc::clone(&q_barrier),
    );
    let (sid1, sid2) = (session.id.clone(), session.id.clone());
    let r3_finish = Arc::clone(&r3);
    let qt1 = tokio::spawn(async move {
        qb1.wait().await;
        agent_queue_steer(&qs1, &sid1, &qid1).await.unwrap();
    });
    let qt2 = tokio::spawn(async move {
        qb2.wait().await;
        agent_queue_steer(&qs2, &sid2, &qid2).await.unwrap();
    });
    let qtf = tokio::spawn(async move {
        qbf.wait().await;
        finish(&qsf, &r3_finish, Err(AppError::cancelled())).await;
    });
    let _ = tokio::join!(qt1, qt2, qtf);
    let q_after: Vec<String> = agent::list_queue(&world.state.db().conn().unwrap(), &session.id)
        .unwrap()
        .into_iter()
        .map(|q| spanbay_llm::llm::hub::text_of(&q.parts))
        .collect();
    assert_eq!(q_after.len(), 2, "{q_after:?}");
    assert_eq!(q_after.iter().filter(|t| *t == "q-one").count(), 1);
    assert_eq!(q_after.iter().filter(|t| *t == "q-two").count(), 1);
}

/// `board_create` quit while waiting at its internal confirmation gate preserves placeholder +
/// gate and applies on answer; `board_propose_change` (with `rework`) crashed after its gate is
/// gone settles `Unknown` and forces `resume_repeat` even in Full access.
#[tokio::test(flavor = "multi_thread")]
async fn board_quit_at_gate_resumes_and_post_gate_rework_crash_settles_unknown_with_repeat_ask() {
    // Part 1: Clean quit while `board_create` waits at its internal Question gate.
    let replace_args = json!({
        "title": "Replaced Board",
        "stages": [{"title": "S", "tasks": [{"key": "a", "title": "Alpha", "brief": "do", "function": "researcher"}]}]
    })
    .to_string();
    let args_c = replace_args.clone();
    let world1 = world(move |_, request| {
        if is_subagent(request) {
            text_answer("node done")
        } else if has_tool_result(request) {
            text_answer("board replaced")
        } else {
            call_answer("tc_rep", BOARD_CREATE, &args_c)
        }
    });
    let s1 = chat(&world1, ToolApproval::AutoAll, None);
    let initial_draft: BoardDraft = serde_json::from_value(json!({
        "title": "Existing Board",
        "origin": "auto",
        "stages": [{"title": "S", "tasks": [{"key": "a", "title": "Alpha", "function": "researcher"}]}]
    }))
    .unwrap();
    replace_and_start(&world1.state, &s1.id, initial_draft)
        .await
        .unwrap();
    wait_until("initial board done", || {
        agent_board_get(&world1.state, &s1.id)
            .unwrap()
            .is_some_and(|v| v.board.status == BoardStatus::Done)
    })
    .await;
    let r_rep = agent_run_start(&world1.state, input(&s1, "replace it"))
        .await
        .unwrap();
    wait_until("board_create confirmation gate opens", || {
        world1
            .state
            .agent
            .gates
            .open_gate(&r_rep.run_id, GateKind::Question)
            .is_some()
    })
    .await;
    agent_work_stop(&world1.state).await;
    restart(&world1);
    // Placeholder and Question gate must both survive clean quit.
    let kept = agent_gates_restored(&world1.state, Some(&s1.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, PendingGateKind::Question);
    assert_eq!(kept[0].gate_id, "tc_rep");
    assert_eq!(
        agent_board_get(&world1.state, &s1.id)
            .unwrap()
            .unwrap()
            .board
            .title,
        "Existing Board"
    );
    // Answer "Confirm" (choice 1) -> resumes and replaces the board without asking again.
    assert!(
        agent_gate_answer(
            &world1.state,
            &r_rep.run_id,
            "tc_rep",
            RestoredAnswer::Question(AgentQuestionAnswer {
                choices: vec![1],
                ..AgentQuestionAnswer::default()
            }),
        )
        .await
        .unwrap()
    );
    wait_until("replaced board finishes", || {
        agent_board_get(&world1.state, &s1.id)
            .unwrap()
            .is_some_and(|v| {
                v.board.title == "Replaced Board" && v.board.status == BoardStatus::Done
            })
    })
    .await;

    // Part 2: `board_propose_change` with `rework` crashed AFTER its gate closed & effect applied.
    let change_args = json!({
        "title": "Existing Board",
        "rework": ["a"],
        "stages": [{"title": "S", "tasks": [{"key": "a", "title": "Alpha", "brief": "redo", "function": "researcher"}]}]
    })
    .to_string();
    let change_c = change_args.clone();
    let world2 = world(move |_, request| {
        if is_subagent(request) {
            text_answer("node done")
        } else if carries_unknown(request) {
            call_answer("tc_chg_repeat", BOARD_PROPOSE_CHANGE, &change_c)
        } else {
            text_answer("done")
        }
    });
    let s2 = chat(&world2, ToolApproval::AutoAll, None);
    let draft2: BoardDraft = serde_json::from_value(json!({
        "title": "Existing Board",
        "origin": "auto",
        "stages": [{"title": "S", "tasks": [{"key": "a", "title": "Alpha", "function": "researcher"}]}]
    }))
    .unwrap();
    replace_and_start(&world2.state, &s2.id, draft2)
        .await
        .unwrap();
    wait_until("board2 done", || {
        agent_board_get(&world2.state, &s2.id)
            .unwrap()
            .is_some_and(|v| v.board.status == BoardStatus::Done)
    })
    .await;
    let crashed = crashed_mid_call(
        &world2,
        &s2,
        "tc_chg",
        BOARD_PROPOSE_CHANGE,
        "internal",
        &change_args,
        ReplayClass::SideEffect,
    );
    restart(&world2);
    // Recovering revokes AutoAll; re-enable AutoAll to prove `resume_repeat` asks even in Full access.
    let mut updated = agent::get_agent_session(&world2.state.db().conn().unwrap(), &s2.id)
        .unwrap()
        .unwrap();
    updated.permission_mode = ToolApproval::AutoAll;
    world2
        .state
        .db()
        .write(|tx| agent::save_agent_session(tx, &updated))
        .unwrap();

    let resumed = agent_run_resume(&world2.state, &crashed).await.unwrap();
    wait_until(
        "board_propose_change repeat forces approval even in AutoAll",
        || pending(&world2, "tc_chg_repeat"),
    )
    .await;
    let main_requests: Vec<Recorded> = world2
        .upstream
        .requests()
        .into_iter()
        .filter(|request| !is_subagent(request))
        .collect();
    assert_eq!(main_requests.len(), 1);
    assert!(carries_unknown(&main_requests[0]));
    let asked = world2.state.agent.approvals.list();
    assert_eq!(
        asked[0]
            .card
            .as_ref()
            .and_then(|card| card.why_code.as_deref()),
        Some("resume_repeat")
    );
    agent_run_stop(&world2.state, &resumed.run_id);
}

/// `create_request` without a journal row settles `Unknown` (never false "files unchanged") and
/// repeating it triggers `resume_repeat`.
#[tokio::test(flavor = "multi_thread")]
async fn nonjournaled_create_request_settles_unknown_and_repeats_ask() {
    let req_args = json!({
        "collection": "Billing",
        "name": "POST /refunds",
        "method": "POST",
        "url": "https://api.example/refunds"
    })
    .to_string();
    let req_c = req_args.clone();
    let world = world(move |_, request| {
        if carries_unknown(request) {
            call_answer("cr_repeat", "create_request", &req_c)
        } else {
            text_answer("done")
        }
    });
    world
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            workspace::save_workspace(tx, &Workspace::new("ws_bill", "Billing").unwrap())?;
            workspace::save_collection(
                tx,
                &Collection::new("col_bill", "ws_bill", "Billing").unwrap(),
            )?;
            Ok(())
        })
        .unwrap();
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_session_bind_spanbay(&world.state, &session.id, "ws_bill", None).unwrap();
    let crashed = crashed_mid_call(
        &world,
        &session,
        "cr1",
        "create_request",
        "spanbay_write",
        &req_args,
        ReplayClass::SideEffect,
    );
    restart(&world);
    let mut full = agent::get_agent_session(&world.state.db().conn().unwrap(), &session.id)
        .unwrap()
        .unwrap();
    full.permission_mode = ToolApproval::AutoAll;
    world
        .state
        .db()
        .write(|tx| agent::save_agent_session(tx, &full))
        .unwrap();
    let resumed = agent_run_resume(&world.state, &crashed).await.unwrap();
    wait_until("create_request repeat asks", || {
        pending(&world, "cr_repeat")
    })
    .await;
    let body = world.upstream.requests()[0].body.to_string();
    assert!(body.contains(UNKNOWN_RESULT), "{body}");
    assert!(!body.contains("files are unchanged"), "{body}");
    let asked = world.state.agent.approvals.list();
    assert_eq!(
        asked[0]
            .card
            .as_ref()
            .and_then(|card| card.why_code.as_deref()),
        Some("resume_repeat")
    );
    agent_run_stop(&world.state, &resumed.run_id);
}

/// A restored Continue answer for a token cap (`cost:tokens:1000`) is never consumed by a
/// tightened USD cap (`cost:USD:5000000`), and still applies once the USD cap is answered.
#[tokio::test(flavor = "multi_thread")]
async fn cost_gate_answer_binds_to_exact_currency_and_cap() {
    let world = world(|_, _| text_answer("all clear"));
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let target = session.target.clone().unwrap();
    let mut interrupted = initial_summary(&session.id, AgentRunKind::Main, &target);
    interrupted.status = AgentRunStatus::Running;
    let user = new_message(
        &session.id,
        Some(&interrupted.run_id),
        AgentRole::User,
        vec![HubPart::text("keep going")],
    );
    let mut spend = BTreeMap::new();
    spend.insert("USD".to_owned(), 10_000_000);
    let token_gate = PendingGate {
        run_id: interrupted.run_id.clone(),
        gate_id: "cost:tokens:1000".to_owned(),
        session_id: session.id.clone(),
        call_id: None,
        kind: PendingGateKind::Cost,
        payload: json!({"spent": 2000, "cap": 1000, "next_cap": 3000, "currency": null}),
        card_digest: String::new(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    };
    world
        .state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            agent::insert_agent_run(tx, &interrupted)?;
            agent::set_run_counters(
                tx,
                &interrupted.run_id,
                &RunCounters {
                    tokens: 2_000,
                    spend,
                    ..RunCounters::default()
                },
            )?;
            agent::append_agent_message(tx, &user)?;
            agent::open_pending_gate(tx, &token_gate)?;
            Ok(())
        })
        .unwrap();
    settings_update(
        &world.state,
        SettingsSection::Ai,
        &json!({"agent": {"cost_cap_usd": 5.0, "max_run_tokens": 1000}}),
    )
    .unwrap();
    restart(&world);

    assert!(
        agent_gate_answer(
            &world.state,
            &interrupted.run_id,
            "cost:tokens:1000",
            RestoredAnswer::Cost { proceed: true },
        )
        .await
        .unwrap()
    );
    // Resumed run must pause at the tighter USD cap rather than consuming the token-cap answer.
    wait_until("USD cost gate opens", || {
        world
            .state
            .agent
            .runs
            .active_for_session(&session.id)
            .and_then(|run| {
                world
                    .state
                    .agent
                    .gates
                    .open_gate(&run.run_id, GateKind::Cost)
            })
            .is_some()
    })
    .await;
    let live_run = world
        .state
        .agent
        .runs
        .active_for_session(&session.id)
        .unwrap();
    assert_eq!(
        world
            .state
            .agent
            .gates
            .open_gate(&live_run.run_id, GateKind::Cost)
            .as_deref(),
        Some("cost:USD:5000000")
    );
    // Approving the USD cap lets the restored `cost:tokens:1000` answer satisfy the token cap
    // without a second pause.
    assert!(agent_run_continue(&world.state, &live_run.run_id, true));
    wait_until("run finishes after USD approval", || {
        world
            .state
            .agent
            .runs
            .active_for_session(&session.id)
            .is_none()
    })
    .await;
    assert_eq!(world.upstream.requests().len(), 1);
}

/// Concurrent `agent_gate_answer` and `agent_run_resume` are serialized by one transaction: an
/// accepted answer is always consumed by the resumed run (never silently dropped).
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_gate_answer_and_resume_never_drops_an_accepted_answer() {
    let world = world(|_, request| {
        if has_tool_result(request) {
            text_answer("done")
        } else {
            call_answer(
                "call_race",
                "write_file",
                r#"{"path":"raced.txt","content":"ok"}"#,
            )
        }
    });
    let workspace = TempDir::new("gate-race");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let started = agent_run_start(&world.state, input(&session, "write"))
        .await
        .unwrap();
    wait_until("approval", || pending(&world, "call_race")).await;
    agent_work_stop(&world.state).await;
    restart(&world);

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let (st_a, st_r) = (world.state.clone(), world.state.clone());
    let (b_a, b_r) = (Arc::clone(&barrier), Arc::clone(&barrier));
    let (id_a, id_r) = (started.run_id.clone(), started.run_id.clone());
    let ans_task = tokio::spawn(async move {
        b_a.wait().await;
        agent_gate_answer(&st_a, &id_a, "call_race", once(ApprovalDecision::Allow)).await
    });
    let res_task = tokio::spawn(async move {
        b_r.wait().await;
        agent_run_resume(&st_r, &id_r).await
    });
    let (ans_res, res_res) = tokio::join!(ans_task, res_task);
    let answered = ans_res.unwrap().unwrap();
    let _ = res_res.unwrap();
    if answered {
        // Answer committed before take_up's CAS -> MUST be consumed without re-asking!
        wait_until("resumed run completes with consumed answer", || {
            world
                .state
                .agent
                .runs
                .active_for_session(&session.id)
                .is_none()
        })
        .await;
        assert_eq!(
            fs::read_to_string(workspace.path().join("raced.txt")).unwrap(),
            "ok"
        );
    } else {
        // take_up won first and deleted the gate -> answer returned stale; fresh approval opens.
        wait_until("fresh approval opens when take_up won", || {
            pending(&world, "call_race")
        })
        .await;
        let live_run = world.state.agent.approvals.list()[0].run_id.clone();
        agent_run_stop(&world.state, &live_run);
    }
}

/// Restored `PlanApprove` and `PlanReject` bind strictly to `(run_id, gate_id)` CAS, and empty
/// `PlanRevise` is rejected with `Validation`.
#[tokio::test(flavor = "multi_thread")]
async fn restored_plan_approve_reject_and_empty_revise_bind_to_exact_gate() {
    let world = world(|_, request| {
        if is_subagent(request) {
            text_answer("node done")
        } else {
            text_answer("carrying out plan")
        }
    });
    let make_kept_plan = |session: &AgentSession, gate_id: &str, with_board: bool| -> String {
        let target = session.target.clone().unwrap();
        let mut summary = initial_summary(&session.id, AgentRunKind::Main, &target);
        summary.status = AgentRunStatus::Running;
        let run_id = summary.run_id.clone();
        let board = with_board.then(|| {
            serde_json::from_value::<BoardDraft>(json!({
                "title": "Plan Board",
                "origin": "plan",
                "stages": [{"title": "S", "tasks": [{"key": "a", "title": "Alpha", "function": "researcher"}]}]
            }))
            .unwrap()
        });
        let card = plan_card(
            &run_id,
            gate_id,
            "1. Do the thing".to_owned(),
            Some("Plan Title".to_owned()),
            board,
            1,
        );
        let gate = PendingGate {
            run_id: run_id.clone(),
            gate_id: gate_id.to_owned(),
            session_id: session.id.clone(),
            call_id: Some(gate_id.to_owned()),
            kind: PendingGateKind::Plan,
            payload: serde_json::to_value(&card).unwrap(),
            card_digest: String::new(),
            status: PendingGateStatus::Open,
            answer: None,
            opened_ms: 1,
            answered_ms: None,
        };
        world
            .state
            .db()
            .write(|tx| -> Result<(), spanbay_store::StorageError> {
                agent::insert_agent_run(tx, &summary)?;
                agent::open_pending_gate(tx, &gate)?;
                Ok(())
            })
            .unwrap();
        run_id
    };

    // Approve path + empty PlanRevise validation.
    let s_ok = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_plan_set(&world.state, &s_ok.id, true).await.unwrap();
    let r_ok = make_kept_plan(&s_ok, "plan_ok", true);
    restart(&world);
    assert!(matches!(
        agent_gate_answer(
            &world.state,
            &r_ok,
            "plan_ok",
            RestoredAnswer::PlanRevise {
                text: "   ".to_owned()
            }
        )
        .await,
        Err(AppError::Validation { .. })
    ));
    assert!(
        agent_gate_answer(
            &world.state,
            &r_ok,
            "plan_ok",
            RestoredAnswer::PlanApprove {
                mode: Some(ToolApproval::Ask),
                text: Some("Run it".to_owned()),
            }
        )
        .await
        .unwrap()
    );
    // Exact gate already deleted: second answer is stale.
    assert!(
        !agent_gate_answer(
            &world.state,
            &r_ok,
            "plan_ok",
            RestoredAnswer::PlanApprove {
                mode: None,
                text: None,
            }
        )
        .await
        .unwrap()
    );
    assert!(!world.state.agent.plan_active(&s_ok.id));
    wait_until("plan board finishes", || {
        agent_board_get(&world.state, &s_ok.id)
            .unwrap()
            .is_some_and(|v| v.board.title == "Plan Board" && v.board.status == BoardStatus::Done)
    })
    .await;
    wait_until("plan execution run finishes", || {
        world
            .state
            .agent
            .runs
            .active_for_session(&s_ok.id)
            .is_none()
    })
    .await;

    // Reject path: deletes exact gate, dismisses run, leaves Plan mode.
    let s_no = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_plan_set(&world.state, &s_no.id, true).await.unwrap();
    let r_no = make_kept_plan(&s_no, "plan_no", false);
    restart(&world);
    assert!(
        agent_gate_answer(&world.state, &r_no, "plan_no", RestoredAnswer::PlanReject)
            .await
            .unwrap()
    );
    assert!(
        !agent_gate_answer(&world.state, &r_no, "plan_no", RestoredAnswer::PlanReject)
            .await
            .unwrap()
    );
    assert!(!world.state.agent.plan_active(&s_no.id));
    assert_eq!(resume_state(&world, &r_no), Some(ResumeState::Dismissed));
    assert!(
        agent_gates_restored(&world.state, Some(&s_no.id))
            .unwrap()
            .is_empty()
    );
}

/// When a board node resumes across a restart, its handoff `<node_facts>` for downstream nodes
/// includes files changed both before and after the restart.
#[tokio::test(flavor = "multi_thread")]
async fn resumed_board_node_handoff_facts_include_pre_restart_changes() {
    let world = world(|_, request| {
        if !is_subagent(request) {
            return text_answer("done");
        }
        let prompt = last_user_text(request);
        if prompt.contains("Task: Consumer") {
            return text_answer("verified both");
        }
        let tool_results = request.body["messages"].as_array().map_or(0, |msgs| {
            msgs.iter().filter(|m| m["role"] == "tool").count()
        });
        match tool_results {
            0 => call_answer(
                "tc_a",
                "write_file",
                r#"{"path":"a.txt","content":"one\n"}"#,
            ),
            1 => call_answer(
                "tc_b",
                "write_file",
                r#"{"path":"b.txt","content":"two\n"}"#,
            ),
            _ => text_answer("wrote a and b"),
        }
    });
    let workspace = TempDir::new("node-facts-chain");
    let session = chat(&world, ToolApproval::Ask, Some(workspace.path()));
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Two Stage",
        "origin": "auto",
        "stages": [
            {"title": "Write", "tasks": [
                {"key": "w", "title": "Writer", "function": "implementer", "writes": ["a.txt", "b.txt"]}
            ]},
            {"title": "Check", "tasks": [
                {"key": "c", "title": "Consumer", "function": "researcher"}
            ]}
        ]
    }))
    .unwrap();
    replace_and_start(&world.state, &session.id, draft)
        .await
        .unwrap();
    wait_until("first write approval", || pending(&world, "tc_a")).await;
    let r1 = world.state.agent.approvals.list()[0].run_id.clone();
    assert!(
        answer(
            &world.state,
            &r1,
            "tc_a",
            ApprovalDecision::Allow,
            ApprovalScope::Once,
            None,
            None,
        )
        .unwrap()
    );
    wait_until("second write approval", || pending(&world, "tc_b")).await;
    agent_work_stop(&world.state).await;
    restart(&world);

    assert!(agent_board_resume(&world.state, &session.id).await.unwrap());
    wait_until("second write asks on resumed node", || {
        pending(&world, "tc_b")
    })
    .await;
    let r2 = world.state.agent.approvals.list()[0].run_id.clone();
    assert_ne!(r2, r1);
    assert!(
        answer(
            &world.state,
            &r2,
            "tc_b",
            ApprovalDecision::Allow,
            ApprovalScope::Once,
            None,
            None,
        )
        .unwrap()
    );
    wait_until("board finishes", || {
        agent_board_get(&world.state, &session.id)
            .unwrap()
            .is_some_and(|v| v.board.status == BoardStatus::Done)
    })
    .await;

    let view = agent_board_get(&world.state, &session.id).unwrap().unwrap();
    let writer_out: NodeOutput = serde_json::from_str(
        view.board.stages[0].tasks[0]
            .output_json
            .as_deref()
            .unwrap(),
    )
    .unwrap();
    let paths: Vec<&str> = writer_out
        .facts
        .changed_files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, ["a.txt", "b.txt"]);

    let consumer_req = world
        .upstream
        .requests()
        .into_iter()
        .find(|r| is_subagent(r) && last_user_text(r).contains("Task: Consumer"))
        .unwrap();
    let brief = last_user_text(&consumer_req);
    assert!(brief.contains("a.txt (create +1 -0)"), "{brief}");
    assert!(brief.contains("b.txt (create +1 -0)"), "{brief}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_at_a_subagents_restored_cost_gate_dismisses_the_parent_main_run_too() {
    let handler = |_: usize, request: &Recorded| {
        if is_subagent(request) {
            if has_tool_result(request) {
                text_answer("child done")
            } else {
                super::upstream::Reply::Sse(vec![
                    spanbay_app::test_upstream::sse(&json!({
                        "id": "chatcmpl-1",
                        "object": "chat.completion.chunk",
                        "created": 1,
                        "model": "fake-model-1",
                        "choices": [{
                            "index": 0,
                            "delta": {
                                "role": "assistant",
                                "tool_calls": [{
                                    "index": 0,
                                    "id": "child_r",
                                    "type": "function",
                                    "function": {"name": "read_file", "arguments": r#"{"path":"note.txt"}"#}
                                }]
                            },
                            "finish_reason": "tool_calls"
                        }],
                        "usage": {"prompt_tokens": 600, "completion_tokens": 600, "total_tokens": 1200}
                    })),
                    "data: [DONE]\n\n".to_owned(),
                ])
            }
        } else if has_tool_result(request) {
            text_answer("parent done")
        } else {
            call_answer(
                "parent_task",
                "task",
                &json!({
                    "description": "Expensive child",
                    "prompt": "do work",
                    "kind": "general"
                })
                .to_string(),
            )
        }
    };
    let world = world(handler);
    let ws = TempDir::new("sub-cost-dismiss");
    fs::write(ws.path().join("note.txt"), "hi").unwrap();
    settings_update(
        &world.state,
        SettingsSection::Ai,
        &json!({"agent": {"max_run_tokens": 1000}}),
    )
    .unwrap();
    let session = chat(&world, ToolApproval::AutoAll, Some(ws.path()));
    let parent_started = agent_run_start(&world.state, input(&session, "delegate"))
        .await
        .unwrap();
    wait_until("subagent cost pause", || {
        world.state.agent.runs.active_runs().iter().any(|r| {
            r.kind == AgentRunKind::Subagent
                && world
                    .state
                    .agent
                    .gates
                    .open_gate(&r.run_id, GateKind::Cost)
                    .is_some()
        })
    })
    .await;
    agent_work_stop(&world.state).await;
    restart(&world);

    let kept = agent_gates_restored(&world.state, Some(&session.id)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, PendingGateKind::Cost);
    let child_run_id = kept[0].run_id.clone();
    assert_ne!(child_run_id, parent_started.run_id);

    assert!(
        agent_gate_answer(
            &world.state,
            &child_run_id,
            &kept[0].gate_id,
            RestoredAnswer::Cost { proceed: false },
        )
        .await
        .unwrap()
    );
    assert_eq!(
        resume_state(&world, &child_run_id),
        Some(ResumeState::Dismissed)
    );
    assert_eq!(
        resume_state(&world, &parent_started.run_id),
        Some(ResumeState::Dismissed),
        "dismissing a sub-agent cost gate must also dismiss its owning Main run"
    );
}
