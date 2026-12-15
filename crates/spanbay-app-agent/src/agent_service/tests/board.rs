//! The run board (D-394 to D-397): the scheduler's dispatch rules, a plan-built board run end
//! to end, the replace and change confirmations, and the composer's board switch.

use std::sync::Arc;

use serde_json::json;
use spanbay_agent::agent::dto::{AgentRunInput, AgentRunStarted};
use spanbay_agent::agent::registry::ActiveRun;
use spanbay_agent::agent::tools::board::{BOARD_CREATE, BOARD_PROPOSE_CHANGE, CAPS};
use spanbay_agent::agent::tools::submit_plan::SUBMIT_PLAN;
use spanbay_app_state::settings_update;
use spanbay_base::cancel::CancelToken;
use spanbay_llm::llm::hub::{HubPart, text_of};
use spanbay_model::agent::board::{
    Board, BoardDraft, BoardGate, BoardGateNode, BoardMode, BoardOrigin, BoardStatus,
    BoardTaskStatus, NodeEndReason, NodeOutput, RunFacts,
};
use spanbay_model::agent::{
    AgentEvent, AgentQuestionAnswer, AgentRunKind, AgentRunStatus, AgentSession, ApprovalDecision,
    ApprovalScope, HumanGateBody, HumanGateDto,
};
use spanbay_model::settings::{SettingsSection, ToolApproval};
use spanbay_store::agent;

use super::super::board_scheduler::{
    Step, live, node_result, plan, record_node, replace_and_start,
};
use super::super::{
    agent_board_get, agent_board_node_changes, agent_board_node_confirm, agent_board_node_retry,
    agent_board_node_skip, agent_board_node_stop, agent_board_pause, agent_board_resume,
    agent_board_stop, agent_plan_approve, agent_plan_set, agent_question_answer, agent_queue_add,
    agent_queue_resume, agent_run_start, agent_run_steer, agent_run_stop_all, agent_session_delete,
    agent_session_delete_message,
};
use super::TempDir;
use super::run::{
    Seen, World, answer, chat, events, input, messages_of, wait_terminal, wait_until, watch, world,
};
use super::upstream::{
    Recorded, Reply, call_answer, has_tool_result, is_subagent, last_user_text, offers, text_answer,
};
use crate::agent_tools::subagent::ChildEnd;

fn node(key: &str, title: &str, deps: &[&str], writes: &[&str]) -> serde_json::Value {
    json!({"key": key, "title": title, "function": "researcher", "depends_on": deps, "writes": writes})
}

fn board_of(world: &World, session: &AgentSession) -> Option<Board> {
    agent_board_get(&world.state, &session.id)
        .unwrap()
        .map(|view| view.board)
}

fn task_id(board: &Board, key: &str) -> String {
    board
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .find(|task| task.key == key)
        .unwrap()
        .id
        .clone()
}

fn status_of(board: &Board, key: &str) -> BoardTaskStatus {
    board
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .find(|task| task.key == key)
        .unwrap()
        .status
}

/// What a node run would leave, written as the scheduler does, with its live slot freed.
fn end_node(
    world: &World,
    session: &AgentSession,
    key: &str,
    status: BoardTaskStatus,
    report: &str,
) {
    let id = task_id(&board_of(world, session).unwrap(), key);
    let output = NodeOutput {
        end: NodeEndReason::Completed,
        attempt: 1,
        run_id: format!("ar_{key}"),
        session_id: Some(format!("as_{key}")),
        report: report.to_owned(),
        facts: RunFacts::default(),
    };
    world
        .state
        .db()
        .write(|tx| {
            agent::record_board_task_output(
                tx,
                &id,
                Some(report),
                Some(&serde_json::to_string(&output).unwrap()),
                None,
                1,
            )?;
            agent::set_board_task_status(tx, &id, status, 1)
        })
        .unwrap();
    live(&world.state)
        .get_mut(&session.id)
        .unwrap()
        .nodes
        .remove(&id);
}

fn keys(step: &Step) -> Vec<String> {
    step.dispatch
        .iter()
        .map(|start| start.task.key.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_scheduler_keeps_stage_order_dependencies_node_slots_and_shared_files_apart() {
    let world = world(|_, _| text_answer("unused"));
    let state = &world.state;
    settings_update(
        state,
        SettingsSection::Ai,
        &json!({"agent": {"board_concurrency": 2}}),
    )
    .unwrap();
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto",
        "stages": [
            {"title": "One", "tasks": [
                node("a", "A", &[], &["src/x.rs"]),
                node("b", "B", &[], &["src"]),
                node("c", "C", &[], &[]),
                node("d", "D", &["a"], &[]),
                node("f", "F", &["d"], &[]),
            ]},
            {"title": "Two", "tasks": [node("e", "E", &[], &[])]}
        ]
    }))
    .unwrap();
    state
        .db()
        .write(|tx| agent::replace_board(tx, &session.id, &draft, CAPS, 1))
        .unwrap();

    // The first pass makes the root run, which must get its top-level slot first.
    let first = plan(state, &session.id).unwrap();
    assert!(first.acquire.is_some());
    assert!(first.dispatch.is_empty());
    live(state).get_mut(&session.id).unwrap().has_slot = true;

    // b writes the folder holding a's file and d waits for a; two node slots.
    assert_eq!(keys(&plan(state, &session.id).unwrap()), ["a", "c"]);
    end_node(&world, &session, "a", BoardTaskStatus::Done, "A-report");
    // One slot is free: b now (a is done), d waits for the slot.
    assert_eq!(keys(&plan(state, &session.id).unwrap()), ["b"]);
    end_node(&world, &session, "b", BoardTaskStatus::Done, "B-report");
    end_node(&world, &session, "c", BoardTaskStatus::Done, "C-report");
    let step = plan(state, &session.id).unwrap();
    // e waits for its whole stage before it.
    assert_eq!(keys(&step), ["d"]);
    let brief = &step.dispatch[0].brief;
    assert!(brief.contains("A-report"), "{brief}");
    assert!(brief.contains("source=\"node:a\""), "{brief}");
    assert!(!brief.contains("B-report"), "{brief}");

    // A failed node blocks its dependent; nothing can run, so the board ends in error.
    end_node(&world, &session, "d", BoardTaskStatus::Failed, "");
    let step = plan(state, &session.id).unwrap();
    assert!(step.dispatch.is_empty());
    assert!(step.end_root.is_some());
    let board = board_of(&world, &session).unwrap();
    assert_eq!(board.status, BoardStatus::Error);
    assert_eq!(status_of(&board, "f"), BoardTaskStatus::Blocked);
    assert_eq!(status_of(&board, "e"), BoardTaskStatus::Pending);
    assert!(live(state).get(&session.id).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gate_node_asks_the_user_instead_of_running_and_a_rejection_blocks_its_dependents() {
    let world = world(|_, _| text_answer("node report"));
    let state = &world.state;
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto",
        "stages": [{"title": "One", "tasks": [
            {"key": "g", "title": "Check", "function": "reviewer", "kind": "gate"},
            node("a", "After", &["g"], &[]),
        ]}]
    }))
    .unwrap();
    replace_and_start(state, &session.id, draft).await.unwrap();
    let board_is = |status: BoardStatus| {
        let (world, session) = (&world, &session);
        move || board_of(world, session).is_some_and(|board| board.status == status)
    };
    wait_until("the gate asks", board_is(BoardStatus::Attention)).await;
    let board = board_of(&world, &session).unwrap();
    let gate = task_id(&board, "g");
    assert_eq!(status_of(&board, "g"), BoardTaskStatus::Running);
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Pending);
    let view = agent_board_get(state, &session.id).unwrap().unwrap();
    assert!(
        !view.node_runs.contains_key(&gate),
        "a gate runs no sub-agent"
    );

    assert!(agent_board_node_confirm(state, &session.id, &gate, false));
    wait_until(
        "the rejection stops the board",
        board_is(BoardStatus::Error),
    )
    .await;
    let board = board_of(&world, &session).unwrap();
    assert_eq!(status_of(&board, "g"), BoardTaskStatus::Failed);
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Blocked);

    // A retry asks again; a confirmation lets its dependent run.
    agent_board_node_retry(state, &session.id, &gate, None, false)
        .await
        .unwrap();
    wait_until("the gate asks again", board_is(BoardStatus::Attention)).await;
    assert!(agent_board_node_confirm(state, &session.id, &gate, true));
    wait_until("the board finishes", board_is(BoardStatus::Done)).await;
    let board = board_of(&world, &session).unwrap();
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Done);
    assert!(!agent_board_node_confirm(state, &session.id, &gate, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_writing_outside_its_declared_files_is_refused_and_goes_on() {
    let world = world(|_, request| {
        if !is_subagent(request) {
            return text_answer("unused");
        }
        if has_tool_result(request) {
            return text_answer("node done");
        }
        call_answer(
            "tc_write",
            "write_file",
            &json!({"path": "b.txt", "content": "x"}).to_string(),
        )
    });
    let folder = TempDir::new("board-writes");
    let session = chat(&world, ToolApproval::AutoReadOnly, Some(folder.path()));
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto",
        "stages": [{"title": "One", "tasks": [
            {"key": "w", "title": "Write", "function": "implementer", "writes": ["a.txt"]}
        ]}]
    }))
    .unwrap();
    replace_and_start(&world.state, &session.id, draft)
        .await
        .unwrap();
    wait_until("the board finishes", || {
        board_of(&world, &session).is_some_and(|board| board.status == BoardStatus::Done)
    })
    .await;
    let refused = world.upstream.requests().iter().any(|request| {
        is_subagent(request)
            && request.body["messages"].to_string().contains(
                "this board node may change only the files it declared (a.txt); b.txt is not one of them",
            )
    });
    assert!(refused, "the model reads why the write was refused");
    assert!(!folder.path().join("b.txt").exists());
}

/// Plans a two-stage board; node runs report by their task title.
fn board_planner(_: usize, request: &Recorded) -> Reply {
    if is_subagent(request) {
        let brief = last_user_text(request);
        let title = ["Alpha", "Beta", "Gamma"]
            .into_iter()
            .find(|title| brief.contains(&format!("Task: {title}")))
            .unwrap_or("other");
        return text_answer(&format!("{title}-report"));
    }
    if offers(request, SUBMIT_PLAN) && !has_tool_result(request) {
        return call_answer(
            "tc_plan",
            SUBMIT_PLAN,
            &json!({
                "plan": "1. Look\n2. Write", "title": "Ship",
                "board": {"title": "Ship", "goal": "ship it", "stages": [
                    {"title": "Look", "tasks": [node("a", "Alpha", &[], &[]), node("b", "Beta", &[], &[])]},
                    {"title": "Write", "tasks": [node("c", "Gamma", &[], &[])]}
                ]}
            })
            .to_string(),
        );
    }
    text_answer("ok")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_plan_builds_its_board_and_runs_it_with_upstream_outputs_handed_down() {
    let world = world(board_planner);
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_plan_set(&world.state, &session.id, true)
        .await
        .unwrap();
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "plan it"))
        .await
        .unwrap();
    wait_until("the plan gate", || {
        events(&seen)
            .iter()
            .any(|e| matches!(e, AgentEvent::GateOpened { .. }))
    })
    .await;
    // The draft is not a board before approval.
    assert!(board_of(&world, &session).is_none());
    agent_plan_approve(
        &world.state,
        &session.id,
        None,
        None,
        Vec::new(),
        Vec::new(),
    )
    .await
    .unwrap();
    wait_until("the board finishes", || {
        board_of(&world, &session).is_some_and(|board| board.status == BoardStatus::Done)
    })
    .await;
    wait_terminal(&seen, 2).await;

    let view = agent_board_get(&world.state, &session.id).unwrap().unwrap();
    assert_eq!(view.board.origin, BoardOrigin::Plan);
    assert_eq!(view.node_runs.len(), 3);
    let gamma = view.board.stages[1].tasks[0].clone();
    assert_eq!(gamma.output_summary.as_deref(), Some("Gamma-report"));

    let requests = world.upstream.requests();
    let at = |title: &str| {
        requests
            .iter()
            .position(|r| is_subagent(r) && last_user_text(r).contains(&format!("Task: {title}")))
            .unwrap()
    };
    // The second stage starts after the first and reads both of its outputs.
    assert!(at("Gamma") > at("Alpha") && at("Gamma") > at("Beta"));
    let gamma_brief = last_user_text(&requests[at("Gamma")]);
    assert!(gamma_brief.contains("Alpha-report") && gamma_brief.contains("Beta-report"));
    // The run after approval is told the board does the work.
    assert!(
        requests
            .iter()
            .any(|r| !is_subagent(r) && last_user_text(r).contains("[Run board]"))
    );
}

/// Builds, replaces or changes the board by what the user wrote; nodes report at once.
fn board_builder(_: usize, request: &Recorded) -> Reply {
    if is_subagent(request) {
        return text_answer("node report");
    }
    // Earlier turns' tool results stay in the history: only a turn's first step acts.
    let answered = request.body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| message["role"] == "tool");
    if answered {
        return text_answer("ok");
    }
    let said = last_user_text(request);
    let stage = |tasks: serde_json::Value| json!([{"title": "S", "tasks": tasks}]);
    if said.contains("build") {
        let args =
            json!({"title": "First", "stages": stage(json!([node("a", "Alpha", &[], &[])]))});
        call_answer("tc_build", BOARD_CREATE, &args.to_string())
    } else if said.contains("replace") {
        let args =
            json!({"title": "Second", "stages": stage(json!([node("a", "Alpha", &[], &[])]))});
        call_answer("tc_replace", BOARD_CREATE, &args.to_string())
    } else if said.contains("change") {
        // A done stage stays as it is; the change adds a stage after it.
        let args = json!({"title": "Second", "stages": [
            {"title": "S", "tasks": [node("a", "Alpha", &[], &[])]},
            {"title": "T", "tasks": [node("n", "Nu", &[], &[])]}
        ]});
        call_answer("tc_change", BOARD_PROPOSE_CHANGE, &args.to_string())
    } else {
        text_answer("ok")
    }
}

/// Starts a turn, answers its board question with option `choice` and waits for its end.
async fn turn_with_answer(
    world: &World,
    session: &AgentSession,
    seen: &Seen,
    text: &str,
    choice: u8,
    terminals: usize,
) -> HumanGateDto {
    let AgentRunStarted { run_id, .. } = agent_run_start(&world.state, input(session, text))
        .await
        .unwrap();
    let gate = {
        let mut gate = None;
        wait_until("the board question", || {
            gate = events(seen).iter().find_map(|e| match e {
                AgentEvent::GateOpened { run_id: r, gate } if *r == run_id => Some(gate.clone()),
                _ => None,
            });
            gate.is_some()
        })
        .await;
        gate.unwrap()
    };
    let gate_id = gate.id.clone();
    let answer = AgentQuestionAnswer {
        choices: vec![choice],
        ..AgentQuestionAnswer::default()
    };
    assert!(agent_question_answer(&world.state, &run_id, &gate_id, answer).unwrap());
    wait_terminal(seen, terminals).await;
    gate
}

/// What a board confirmation card says it is about.
fn board_gate(gate: &HumanGateDto) -> Option<BoardGate> {
    match &gate.body {
        HumanGateBody::Question { board, .. } => board.clone(),
        HumanGateBody::Plan { .. } => None,
    }
}

async fn until_done(world: &World, session: &AgentSession) -> Board {
    wait_until("the board finishes", || {
        board_of(world, session).is_some_and(|board| board.status == BoardStatus::Done)
    })
    .await;
    board_of(world, session).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn replacing_and_changing_a_board_wait_for_the_user_and_keep_finished_nodes() {
    let world = world(board_builder);
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let seen = watch(&world, &session);

    // The first board needs no confirmation.
    agent_run_start(&world.state, input(&session, "build"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let first = until_done(&world, &session).await;
    assert_eq!(first.title, "First");

    // Keeping the current board leaves it as it is.
    let gate = turn_with_answer(&world, &session, &seen, "replace", 2, 2).await;
    assert_eq!(
        board_gate(&gate),
        Some(BoardGate::Replace { done: 1, total: 1 })
    );
    let kept = board_of(&world, &session).unwrap();
    assert_eq!(
        (kept.id.as_str(), kept.title.as_str()),
        (first.id.as_str(), "First")
    );

    // "Treat it as a change" keeps the board and sends the agent to board_propose_change.
    turn_with_answer(&world, &session, &seen, "replace", 3, 3).await;
    assert_eq!(board_of(&world, &session).unwrap().id, first.id);
    assert!(world.upstream.requests().iter().any(|request| {
        !is_subagent(request)
            && request.body["messages"]
                .to_string()
                .contains("wants this request as a change to it: call board_propose_change")
    }));

    // Replacing swaps the whole board.
    turn_with_answer(&world, &session, &seen, "replace", 1, 4).await;
    let second = until_done(&world, &session).await;
    assert_eq!(second.title, "Second");
    assert_ne!(second.id, first.id);
    let alpha = task_id(&second, "a");

    // A confirmed change adds a stage; the finished node keeps its id and result.
    let gate = turn_with_answer(&world, &session, &seen, "change", 1, 5).await;
    assert_eq!(
        board_gate(&gate),
        Some(BoardGate::Change {
            kept_done_stages: 1,
            added: vec![BoardGateNode {
                stage: 2,
                title: "Nu".to_owned(),
            }],
            edited: Vec::new(),
            rework: Vec::new(),
            dropped: Vec::new(),
        })
    );
    let changed = until_done(&world, &session).await;
    assert_eq!(changed.id, second.id);
    assert_eq!(task_id(&changed, "a"), alpha);
    assert_eq!(changed.stages[0].tasks[0].attempt, 1);
    assert_eq!(status_of(&changed, "n"), BoardTaskStatus::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_board_switch_hides_or_forces_the_board_tools() {
    let world = world(|_, _| text_answer("ok"));
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let seen = watch(&world, &session);
    for (index, mode) in [BoardMode::None, BoardMode::Auto, BoardMode::Build]
        .into_iter()
        .enumerate()
    {
        let run = AgentRunInput {
            board_mode: mode,
            ..input(&session, "hello")
        };
        agent_run_start(&world.state, run).await.unwrap();
        wait_terminal(&seen, index + 1).await;
    }
    let requests = world.upstream.requests();
    assert!(!offers(&requests[0], BOARD_CREATE));
    assert!(offers(&requests[1], BOARD_CREATE) && offers(&requests[1], BOARD_PROPOSE_CHANGE));
    let system = |request: &Recorded| {
        request.body["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    assert!(!system(&requests[1]).contains("The user asked for a run board"));
    assert!(system(&requests[2]).contains("The user asked for a run board"));
}

/// Writer nodes (`Alpha`, `Beta`) write a file and so wait for approval; researcher nodes (`R…`)
/// report at once. The main agent builds or changes the board by what the user wrote.
fn approval_builder(_: usize, request: &Recorded) -> Reply {
    let answered = request.body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| message["role"] == "tool");
    if is_subagent(request) {
        let brief = request.body["messages"].to_string();
        // A node is one job: after its write (and any steer after it) it reports.
        if has_tool_result(request) || brief.contains("Task: R") {
            return text_answer("node done");
        }
        let path = if brief.contains("Task: Alpha") {
            "a.txt"
        } else {
            "b.txt"
        };
        return call_answer(
            "tc_write",
            "write_file",
            &json!({"path": path, "content": "x"}).to_string(),
        );
    }
    if answered {
        return text_answer("ok");
    }
    let said = last_user_text(request);
    let writer = |key: &str, title: &str, path: &str| json!({"key": key, "title": title, "function": "implementer", "writes": [path]});
    let board = |stages: serde_json::Value| json!({"title": "Work", "stages": stages});
    if said.contains("one") {
        let args = board(json!([{"title": "S", "tasks": [writer("a", "Alpha", "a.txt")]}]));
        call_answer("tc_one", BOARD_CREATE, &args.to_string())
    } else if said.contains("two") {
        let args = board(json!([{"title": "S", "tasks": [
            writer("a", "Alpha", "a.txt"),
            writer("b", "Beta", "b.txt")
        ]}]));
        call_answer("tc_two", BOARD_CREATE, &args.to_string())
    } else if said.contains("stopret") {
        let args = board(json!([
            {"title": "S", "tasks": [node("a", "Ra", &[], &[]), writer("c", "Alpha", "a.txt")]},
            {"title": "T", "tasks": [node("d", "Rd", &[], &[])]}
        ]));
        call_answer("tc_stopret", BOARD_CREATE, &args.to_string())
    } else if said.contains("badchange") {
        // Drops the finished node: the board refuses it.
        let args = board(json!([{"title": "S", "tasks": [node("n", "Rn", &[], &[])]}]));
        call_answer("tc_bad", BOARD_PROPOSE_CHANGE, &args.to_string())
    } else if said.contains("dep") {
        let args = board(json!([{"title": "S", "tasks": [
            node("a", "Ra", &[], &[]),
            {"key": "b", "title": "Alpha", "function": "implementer", "writes": ["a.txt"], "depends_on": ["a"]}
        ]}]));
        call_answer("tc_dep", BOARD_CREATE, &args.to_string())
    } else if said.contains("change") {
        let args = board(json!([
            {"title": "S", "tasks": [writer("a", "Alpha", "a.txt")]},
            {"title": "T", "tasks": [node("n", "Rn", &[], &[])]}
        ]));
        call_answer("tc_change", BOARD_PROPOSE_CHANGE, &args.to_string())
    } else if said.contains("chain") {
        let args = board(json!([
            {"title": "S", "tasks": [
                node("a", "Ra", &[], &[]),
                node("b", "Rb", &["a"], &[]),
                node("c", "Rc", &[], &[]),
                node("e", "Re", &["b"], &[])
            ]},
            {"title": "T", "tasks": [node("d", "Rd", &[], &[])]}
        ]));
        call_answer("tc_chain", BOARD_CREATE, &args.to_string())
    } else {
        text_answer("chat answer")
    }
}

/// The run of node `key`, once it waits for the user.
async fn waiting_node(world: &World, session: &AgentSession, key: &str) -> String {
    waiting_node_besides(world, session, key, &[]).await
}

/// The run of node `key` other than `earlier` runs, once it waits for the user.
async fn waiting_node_besides(
    world: &World,
    session: &AgentSession,
    key: &str,
    earlier: &[&str],
) -> String {
    let mut run_id = String::new();
    wait_until("the node waits for approval", || {
        let Some(view) = agent_board_get(&world.state, &session.id).unwrap() else {
            return false;
        };
        let Some(run) = view
            .node_runs
            .get(&task_id(&view.board, key))
            .filter(|run| !earlier.contains(&run.as_str()))
        else {
            return false;
        };
        run_id.clone_from(run);
        world
            .state
            .agent
            .runs
            .get(run)
            .is_some_and(|run| run.status() == AgentRunStatus::WaitingApproval)
    })
    .await;
    run_id
}

fn approve(world: &World, run_id: &str) {
    assert!(
        answer(
            &world.state,
            run_id,
            "tc_write",
            ApprovalDecision::Allow,
            ApprovalScope::Once,
            None,
            None,
        )
        .unwrap()
    );
}

async fn until_status(world: &World, session: &AgentSession, status: BoardStatus) {
    wait_until("the board status", || {
        board_of(world, session).is_some_and(|board| board.status == status)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_answers_edits_and_changes_its_board_while_a_node_runs() {
    let world = world(approval_builder);
    let folder = TempDir::new("board-ws");
    let session = chat(&world, ToolApproval::Ask, Some(folder.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "one"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let node_run = waiting_node(&world, &session, "a").await;
    until_status(&world, &session, BoardStatus::Attention).await;

    // A new message runs beside the board.
    agent_run_start(&world.state, input(&session, "hello"))
        .await
        .unwrap();
    wait_terminal(&seen, 2).await;
    // Deleting a message truncates the chat; the board is not tied to it.
    let hello = messages_of(&world, &session)
        .into_iter()
        .rfind(|message| text_of(&message.parts) == "hello")
        .unwrap();
    agent_session_delete_message(&world.state, &session.id, &hello.id).unwrap();
    assert_eq!(
        board_of(&world, &session).unwrap().status,
        BoardStatus::Attention
    );

    // A change confirmed through the main agent lands while the node still waits.
    turn_with_answer(&world, &session, &seen, "change", 1, 3).await;
    assert_eq!(board_of(&world, &session).unwrap().stages.len(), 2);
    assert_eq!(
        world.state.agent.runs.get(&node_run).unwrap().status(),
        AgentRunStatus::WaitingApproval
    );

    approve(&world, &node_run);
    let done = until_done(&world, &session).await;
    assert_eq!(status_of(&done, "n"), BoardTaskStatus::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_board_stays_in_attention_until_no_node_waits() {
    let world = world(approval_builder);
    let folder = TempDir::new("board-ws");
    let session = chat(&world, ToolApproval::Ask, Some(folder.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "two"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let alpha = waiting_node(&world, &session, "a").await;
    let beta = waiting_node(&world, &session, "b").await;
    until_status(&world, &session, BoardStatus::Attention).await;

    approve(&world, &alpha);
    wait_until("the first node finishes", || {
        board_of(&world, &session).is_some_and(|b| status_of(&b, "a") == BoardTaskStatus::Done)
    })
    .await;
    // Beta still waits.
    assert_eq!(
        board_of(&world, &session).unwrap().status,
        BoardStatus::Attention
    );

    approve(&world, &beta);
    until_done(&world, &session).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn retrying_a_done_node_reruns_what_consumed_its_output() {
    let world = world(approval_builder);
    let session = chat(&world, ToolApproval::Ask, None);
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "chain"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let first = until_done(&world, &session).await;

    agent_board_node_retry(
        &world.state,
        &session.id,
        &task_id(&first, "a"),
        Some("look deeper".to_owned()),
        false,
    )
    .await
    .unwrap();
    // b and e consumed a's output (e through b); d read the whole stage; c did not.
    wait_until("the rework finishes", || {
        board_of(&world, &session).is_some_and(|board| {
            board.status == BoardStatus::Done
                && board
                    .stages
                    .iter()
                    .flat_map(|stage| &stage.tasks)
                    .all(|task| task.attempt == if task.key == "c" { 1 } else { 2 })
        })
    })
    .await;
    let board = board_of(&world, &session).unwrap();
    // The earlier runs stay in the history.
    let runs = agent::board_task_run_ids(&world.state.db().conn().unwrap(), &task_id(&board, "e"))
        .unwrap();
    assert_eq!(runs.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_a_node_that_waits_for_approval_keeps_the_approval_and_goes_with_its_next_step() {
    let world = world(approval_builder);
    let folder = TempDir::new("board-ws");
    let session = chat(&world, ToolApproval::Ask, Some(folder.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "one"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let node_run = waiting_node(&world, &session, "a").await;

    assert!(agent_run_steer(&world.state, &node_run, "use tabs", &[], Vec::new(), &[]).unwrap());
    // The board's root run has no conversation to steer.
    let root = live(&world.state)
        .get(&session.id)
        .unwrap()
        .root
        .run_id
        .clone();
    assert!(!agent_run_steer(&world.state, &root, "x", &[], Vec::new(), &[]).unwrap());
    assert_eq!(
        world.state.agent.runs.get(&node_run).unwrap().status(),
        AgentRunStatus::WaitingApproval
    );

    // The approval is still open; once allowed, the next step carries the guidance.
    approve(&world, &node_run);
    until_done(&world, &session).await;
    let after = world
        .upstream
        .requests()
        .into_iter()
        .rfind(|request| is_subagent(request) && has_tool_result(request))
        .unwrap();
    assert!(after.body["messages"].to_string().contains("use tabs"));
    assert!(std::fs::read_to_string(folder.path().join("a.txt")).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_board_cancels_unfinished_nodes_and_resume_runs_them_again() {
    let world = world(approval_builder);
    let folder = TempDir::new("board-ws");
    let session = chat(&world, ToolApproval::Ask, Some(folder.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "two"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    let alpha = waiting_node(&world, &session, "a").await;
    let beta = waiting_node(&world, &session, "b").await;

    assert!(agent_board_stop(&world.state, &session.id).await.unwrap());
    let board = board_of(&world, &session).unwrap();
    assert_eq!(board.status, BoardStatus::Paused);
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Cancelled);
    assert_eq!(status_of(&board, "b"), BoardTaskStatus::Cancelled);
    // The node runs end; their late results do not put the nodes back.
    wait_until("the node runs end", || {
        world
            .state
            .agent
            .runs
            .get(&alpha)
            .is_some_and(|run| !run.status().is_active())
            && live(&world.state).get(&session.id).is_none()
    })
    .await;
    let board = board_of(&world, &session).unwrap();
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Cancelled);
    assert_eq!(board.status, BoardStatus::Paused);

    // Resume runs the cancelled nodes again.
    assert!(agent_board_resume(&world.state, &session.id).await.unwrap());
    let alpha = waiting_node_besides(&world, &session, "a", &[&alpha]).await;
    let beta = waiting_node_besides(&world, &session, "b", &[&beta]).await;
    approve(&world, &alpha);
    approve(&world, &beta);
    until_done(&world, &session).await;
    // A done board has nothing to stop.
    assert!(!agent_board_stop(&world.state, &session.id).await.unwrap());
}

/// Child chats the board's node runs created in chat `session`.
fn child_chats(world: &World, session: &AgentSession) -> i64 {
    world
        .state
        .db()
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM agent_sessions WHERE parent_session_id = ?1",
            [&session.id],
            |row| row.get(0),
        )
        .unwrap()
}

/// A chat in an empty folder whose board of writer nodes was built by "`text`".
async fn writer_board(text: &str) -> (World, TempDir, AgentSession, Seen) {
    let world = world(approval_builder);
    let folder = TempDir::new("board-ws");
    let session = chat(&world, ToolApproval::Ask, Some(folder.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, text))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    (world, folder, session, seen)
}

async fn until_live_gone(world: &World, session: &AgentSession) {
    wait_until("the board's root ends", || {
        live(&world.state).get(&session.id).is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_every_run_pauses_a_running_board_without_starting_nodes_again() {
    let (world, _folder, session, _seen) = writer_board("two").await;
    waiting_node(&world, &session, "a").await;
    waiting_node(&world, &session, "b").await;
    let children = child_chats(&world, &session);

    // The app quitting stops every run, the board's root included.
    assert!(agent_run_stop_all(&world.state) >= 1);
    // The root leaves only after the paused board's nodes have drained.
    until_live_gone(&world, &session).await;
    let board = board_of(&world, &session).unwrap();
    assert_eq!(board.status, BoardStatus::Paused);
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Pending);
    assert_eq!(status_of(&board, "b"), BoardTaskStatus::Pending);
    assert_eq!(
        child_chats(&world, &session),
        children,
        "no node started again"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn resuming_right_after_a_pause_restarts_the_nodes_under_a_fresh_root() {
    let (world, _folder, session, _seen) = writer_board("two").await;
    let alpha = waiting_node(&world, &session, "a").await;
    let beta = waiting_node(&world, &session, "b").await;
    let old_root = live(&world.state)
        .get(&session.id)
        .unwrap()
        .root
        .run_id
        .clone();

    assert!(agent_board_pause(&world.state, &session.id).await.unwrap());
    // The paused nodes may still be draining: resume at once.
    assert!(agent_board_resume(&world.state, &session.id).await.unwrap());
    let alpha_again = waiting_node_besides(&world, &session, "a", &[&alpha]).await;
    let beta = waiting_node_besides(&world, &session, "b", &[&beta]).await;
    let root = live(&world.state)
        .get(&session.id)
        .unwrap()
        .root
        .run_id
        .clone();
    assert_ne!(root, old_root);
    approve(&world, &alpha_again);
    approve(&world, &beta);
    let done = until_done(&world, &session).await;
    assert_eq!(status_of(&done, "a"), BoardTaskStatus::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_node_pauses_alone_and_skipping_it_lets_the_board_finish() {
    let (world, _folder, session, _seen) = writer_board("two").await;
    waiting_node(&world, &session, "a").await;
    let beta = waiting_node(&world, &session, "b").await;
    let board = board_of(&world, &session).unwrap();
    let alpha_id = task_id(&board, "a");

    assert!(agent_board_node_stop(&world.state, &session.id, &alpha_id));
    wait_until("the stopped node pauses", || {
        board_of(&world, &session).is_some_and(|b| status_of(&b, "a") == BoardTaskStatus::Paused)
    })
    .await;
    assert_eq!(
        status_of(&board_of(&world, &session).unwrap(), "b"),
        BoardTaskStatus::Running
    );
    agent_board_node_skip(&world.state, &session.id, &alpha_id)
        .await
        .unwrap();
    approve(&world, &beta);
    let done = until_done(&world, &session).await;
    assert_eq!(status_of(&done, "a"), BoardTaskStatus::Skipped);
    assert_eq!(status_of(&done, "b"), BoardTaskStatus::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn retrying_with_undo_reverts_the_nodes_file_changes_first() {
    let (world, folder, session, _seen) = writer_board("one").await;
    let alpha = waiting_node(&world, &session, "a").await;
    approve(&world, &alpha);
    let done = until_done(&world, &session).await;
    let alpha_id = task_id(&done, "a");
    assert!(folder.path().join("a.txt").exists());
    let changes = agent_board_node_changes(&world.state, &session.id, &alpha_id).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "a.txt");

    agent_board_node_retry(&world.state, &session.id, &alpha_id, None, true)
        .await
        .unwrap();
    // Undone before the node runs again (its new write waits for approval).
    assert!(!folder.path().join("a.txt").exists());
    assert!(
        agent_board_node_changes(&world.state, &session.id, &alpha_id)
            .unwrap()
            .is_empty()
    );
    waiting_node_besides(&world, &session, "a", &[&alpha]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn retrying_a_node_whose_dependent_runs_is_refused() {
    let (world, _folder, session, _seen) = writer_board("dep").await;
    // a reports at once; b (depending on a) waits for approval.
    waiting_node(&world, &session, "b").await;
    let board = board_of(&world, &session).unwrap();
    let refused = agent_board_node_retry(
        &world.state,
        &session.id,
        &task_id(&board, "a"),
        None,
        false,
    )
    .await
    .unwrap_err();
    assert!(refused.message().contains("running"), "{refused}");
    assert_eq!(
        status_of(&board_of(&world, &session).unwrap(), "a"),
        BoardTaskStatus::Done
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_board_refuses_goes_back_to_the_model_without_a_card() {
    let (world, folder, session, seen) = writer_board("one").await;
    let alpha = waiting_node(&world, &session, "a").await;
    approve(&world, &alpha);
    until_done(&world, &session).await;
    drop(folder);

    let started = agent_run_start(&world.state, input(&session, "badchange"))
        .await
        .unwrap();
    wait_terminal(&seen, 2).await;
    assert!(!events(&seen).iter().any(|event| matches!(
        event,
        AgentEvent::GateOpened { run_id, .. } if *run_id == started.run_id
    )));
    assert!(world.upstream.requests().iter().any(|request| {
        !is_subagent(request)
            && request.body["messages"]
                .to_string()
                .contains("The change does not fit the board")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_chat_pauses_its_board_and_forgets_its_switch() {
    let (world, _folder, session, _seen) = writer_board("one").await;
    let alpha = waiting_node(&world, &session, "a").await;
    world
        .state
        .agent
        .set_board_mode(&session.id, BoardMode::Build);

    agent_session_delete(&world.state, &session.id).unwrap();
    until_live_gone(&world, &session).await;
    wait_until("the node run ends", || {
        world
            .state
            .agent
            .runs
            .get(&alpha)
            .is_some_and(|run| !run.status().is_active())
    })
    .await;
    let status: String = world
        .state
        .db()
        .conn()
        .unwrap()
        .query_row(
            "SELECT status FROM agent_boards WHERE session_id = ?1",
            [&session.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "paused");
    assert_eq!(world.state.agent.board_mode(&session.id), BoardMode::Auto);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_with_a_board_is_refused_when_the_switch_is_off() {
    let world = world(board_planner);
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_plan_set(&world.state, &session.id, true)
        .await
        .unwrap();
    let seen = watch(&world, &session);
    let run = AgentRunInput {
        board_mode: BoardMode::None,
        ..input(&session, "plan it")
    };
    agent_run_start(&world.state, run).await.unwrap();
    wait_terminal(&seen, 1).await;
    assert!(
        !events(&seen)
            .iter()
            .any(|event| matches!(event, AgentEvent::GateOpened { .. }))
    );
    let requests = world.upstream.requests();
    assert!(requests.iter().any(|request| {
        request.body["messages"]
            .to_string()
            .contains("submit the plan without `board`")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_turn_runs_with_the_board_switch_it_was_queued_with() {
    let world = world(|_, _| text_answer("ok"));
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let seen = watch(&world, &session);
    // An idle chat sends the queued turn at once.
    agent_queue_add(
        &world.state,
        &session.id,
        vec![HubPart::text("queued")],
        Vec::new(),
        &[],
        BoardMode::None,
    )
    .await
    .unwrap();
    wait_terminal(&seen, 1).await;
    let requests = world.upstream.requests();
    assert!(!offers(&requests[0], BOARD_CREATE));
}

#[test]
fn a_change_drops_the_live_slot_of_a_node_still_starting() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let world = runtime.block_on(async { world(|_, _| text_answer("unused")) });
    let state = &world.state;
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto",
        "stages": [{"title": "One", "tasks": [node("a", "A", &[], &[]), node("b", "B", &[], &[])]}]
    }))
    .unwrap();
    state
        .db()
        .write(|tx| agent::replace_board(tx, &session.id, &draft, CAPS, 1))
        .unwrap();
    plan(state, &session.id).unwrap();
    live(state).get_mut(&session.id).unwrap().has_slot = true;
    assert_eq!(keys(&plan(state, &session.id).unwrap()), ["a", "b"]);
    let a = task_id(&board_of(&world, &session).unwrap(), "a");
    assert!(matches!(
        live(state).get(&session.id).unwrap().nodes.get(&a),
        Some(None)
    ));

    // The change drops a while its run is still being created.
    runtime
        .block_on(super::super::board_scheduler::apply_change(
            state,
            &session.id,
            serde_json::from_value(json!({
                "title": "Ship",
                "stages": [{"title": "One", "tasks": [node("b", "B", &[], &[])]}]
            }))
            .unwrap(),
        ))
        .unwrap();
    assert!(!live(state).get(&session.id).unwrap().nodes.contains_key(&a));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forced_board_in_plan_mode_asks_the_plan_for_a_board() {
    let world = world(board_planner);
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    agent_plan_set(&world.state, &session.id, true)
        .await
        .unwrap();
    let run = AgentRunInput {
        board_mode: BoardMode::Build,
        ..input(&session, "plan it")
    };
    agent_run_start(&world.state, run).await.unwrap();
    wait_until("the first call", || !world.upstream.requests().is_empty()).await;
    assert!(
        world.upstream.requests()[0]
            .body
            .to_string()
            .contains("include `board` in submit_plan")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn retrying_one_node_of_a_stopped_board_leaves_it_paused_with_its_cancelled_nodes() {
    let (world, _folder, session, _seen) = writer_board("stopret").await;
    waiting_node(&world, &session, "c").await;
    wait_until("a reports", || {
        board_of(&world, &session).is_some_and(|b| status_of(&b, "a") == BoardTaskStatus::Done)
    })
    .await;
    assert!(agent_board_stop(&world.state, &session.id).await.unwrap());
    until_live_gone(&world, &session).await;
    let view = agent_board_get(&world.state, &session.id).unwrap().unwrap();
    let a = task_id(&view.board, "a");
    let first = view.node_runs[&a].clone();

    agent_board_node_retry(&world.state, &session.id, &a, None, false)
        .await
        .unwrap();
    wait_until("a ran again and the board waits", || {
        agent_board_get(&world.state, &session.id)
            .unwrap()
            .is_some_and(|view| {
                view.node_runs.get(&a).is_some_and(|run| *run != first)
                    && status_of(&view.board, "a") == BoardTaskStatus::Done
                    && view.board.status == BoardStatus::Paused
            })
    })
    .await;
    until_live_gone(&world, &session).await;
    let view = agent_board_get(&world.state, &session.id).unwrap().unwrap();
    assert_eq!(status_of(&view.board, "c"), BoardTaskStatus::Cancelled);
    assert_eq!(status_of(&view.board, "d"), BoardTaskStatus::Pending);
    assert!(!view.node_runs.contains_key(&task_id(&view.board, "d")));
    assert_eq!(view.board.status, BoardStatus::Paused);
}

#[tokio::test(flavor = "multi_thread")]
async fn retrying_without_a_live_board_puts_orphaned_running_nodes_back_to_pending() {
    let (world, _folder, session, _seen) = writer_board("two").await;
    let alpha = waiting_node(&world, &session, "a").await;
    let beta = waiting_node(&world, &session, "b").await;
    approve(&world, &alpha);
    approve(&world, &beta);
    let done = until_done(&world, &session).await;
    until_live_gone(&world, &session).await;
    // A `running` row no run owns (as a crash or a detached root leaves it).
    let b = task_id(&done, "b");
    world
        .state
        .db()
        .write(|tx| agent::set_board_task_status(tx, &b, BoardTaskStatus::Running, 1))
        .unwrap();

    agent_board_node_retry(&world.state, &session.id, &task_id(&done, "a"), None, false)
        .await
        .unwrap();
    let alpha = waiting_node_besides(&world, &session, "a", &[&alpha]).await;
    let beta = waiting_node_besides(&world, &session, "b", &[&beta]).await;
    approve(&world, &alpha);
    approve(&world, &beta);
    let done = until_done(&world, &session).await;
    assert_eq!(status_of(&done, "b"), BoardTaskStatus::Done);
}

/// A one-stage board of researcher nodes written straight to the store, `paused`.
fn paused_board(world: &World, session: &AgentSession, tasks: serde_json::Value) {
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto", "stages": [{"title": "One", "tasks": tasks}]
    }))
    .unwrap();
    let state = &world.state;
    state
        .db()
        .write(|tx| agent::replace_board(tx, &session.id, &draft, CAPS, 1))
        .unwrap();
    state
        .db()
        .write(|tx| agent::set_board_status(tx, &session.id, BoardStatus::Paused, 1))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_plan_whose_board_cannot_be_built_returns_the_chat_to_plan_with_its_mode() {
    let world = world(board_planner);
    let session = chat(&world, ToolApproval::AutoAll, None);
    agent_plan_set(&world.state, &session.id, true)
        .await
        .unwrap();
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "plan it"))
        .await
        .unwrap();
    wait_until("the plan gate", || {
        events(&seen)
            .iter()
            .any(|e| matches!(e, AgentEvent::GateOpened { .. }))
    })
    .await;
    world
        .state
        .db()
        .conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_boards BEFORE INSERT ON agent_boards
             BEGIN SELECT RAISE(ABORT, 'no boards'); END;",
        )
        .unwrap();

    assert!(
        agent_plan_approve(
            &world.state,
            &session.id,
            None,
            None,
            Vec::new(),
            Vec::new()
        )
        .await
        .is_err()
    );
    assert!(world.state.agent.plan_active(&session.id));
    let stored = agent::get_agent_session(&world.state.db().conn().unwrap(), &session.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.permission_mode, ToolApproval::AutoAll);
    assert!(board_of(&world, &session).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_model_is_gone_keeps_its_queued_message_and_its_board_paused() {
    let world = world(|_, _| text_answer("never"));
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    paused_board(&world, &session, json!([node("a", "A", &[], &[])]));
    spanbay_app_llm::llm_provider_delete(&world.state, "fake").unwrap();
    let no_model = Some(spanbay_base::error::ErrorCode::NoModel);

    world.state.agent.runs.pause_queue(&session.id);
    let queued = agent_queue_add(
        &world.state,
        &session.id,
        vec![HubPart::text("queued")],
        Vec::new(),
        &[],
        BoardMode::Auto,
    )
    .await
    .unwrap();
    let left = agent_queue_resume(&world.state, &session.id).await.unwrap();
    // The very message stays: it never left the queue to be put back.
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, queued[0].id);
    assert!(world.state.agent.runs.queue_paused(&session.id));

    let refused = agent_board_resume(&world.state, &session.id).await;
    assert_eq!(refused.unwrap_err().code(), no_model);
    assert_eq!(
        board_of(&world, &session).unwrap().status,
        BoardStatus::Paused
    );
    // Editing the paused board runs nothing, so it needs no model: Resume checks again.
    let changed = super::super::board_scheduler::apply_change(
        &world.state,
        &session.id,
        serde_json::from_value(json!({
            "title": "Ship",
            "stages": [{"title": "One", "tasks": [node("a", "A", &[], &[]), node("b", "B", &["a"], &[])]}]
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(changed.status, BoardStatus::Paused);
    assert_eq!(changed.stages[0].tasks.len(), 2);
    assert!(live(&world.state).get(&session.id).is_none());
    assert!(world.upstream.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_refused_for_a_busy_chat_leaves_its_board_switch_alone() {
    let world = world(|_, _| text_answer("ok"));
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let busy = ActiveRun::new(
        crate::agent_service::run::initial_summary(
            &session.id,
            AgentRunKind::Main,
            session.target.as_ref().unwrap(),
        ),
        CancelToken::new(),
    );
    world.state.agent.runs.register(&busy).unwrap();
    let run = AgentRunInput {
        board_mode: BoardMode::Build,
        ..input(&session, "hello")
    };
    assert!(agent_run_start(&world.state, run).await.is_err());
    assert_eq!(
        world.state.agent.board_mode(&session.id),
        BoardMode::default()
    );
    world.state.agent.runs.discard(&busy.run_id);
}

#[test]
fn a_node_still_draining_from_an_earlier_root_neither_starts_again_nor_frees_its_files() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let world = runtime.block_on(async { world(|_, _| text_answer("unused")) });
    let state = &world.state;
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    paused_board(
        &world,
        &session,
        json!([
            node("a", "A", &[], &["x.rs"]),
            node("b", "B", &[], &["x.rs"]),
            node("c", "C", &[], &[])
        ]),
    );
    state
        .db()
        .write(|tx| agent::set_board_status(tx, &session.id, BoardStatus::Running, 1))
        .unwrap();
    let a = task_id(&board_of(&world, &session).unwrap(), "a");
    // A paused root's run of `a` that has not ended yet.
    let old = ActiveRun::new(
        crate::agent_service::run::initial_summary(
            "as_old_node",
            AgentRunKind::Subagent,
            session.target.as_ref().unwrap(),
        ),
        CancelToken::new(),
    );
    old.mark_board_node(&a);
    state.agent.runs.register_detached(&old);

    assert!(plan(state, &session.id).unwrap().acquire.is_some());
    live(state).get_mut(&session.id).unwrap().has_slot = true;
    assert_eq!(keys(&plan(state, &session.id).unwrap()), ["c"]);
}

#[test]
fn a_running_node_no_run_holds_fails_on_the_next_pass() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let world = runtime.block_on(async { world(|_, _| text_answer("unused")) });
    let state = &world.state;
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    paused_board(&world, &session, json!([node("a", "A", &[], &[])]));
    let a = task_id(&board_of(&world, &session).unwrap(), "a");
    // Left `running` by a run whose result and failure could not be stored.
    state
        .db()
        .write(|tx| {
            agent::set_board_task_status(tx, &a, BoardTaskStatus::Running, 1)?;
            agent::set_board_status(tx, &session.id, BoardStatus::Running, 1)
        })
        .unwrap();

    plan(state, &session.id).unwrap();
    assert_eq!(
        status_of(&board_of(&world, &session).unwrap(), "a"),
        BoardTaskStatus::Failed
    );
}

#[test]
fn a_node_result_that_cannot_be_stored_fails_the_node_with_the_reason() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let world = runtime.block_on(async { world(|_, _| text_answer("unused")) });
    let state = &world.state;
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    paused_board(&world, &session, json!([node("a", "A", &[], &[])]));
    state
        .db()
        .write(|tx| agent::set_board_status(tx, &session.id, BoardStatus::Running, 1))
        .unwrap();
    plan(state, &session.id).unwrap();
    live(state).get_mut(&session.id).unwrap().has_slot = true;
    assert_eq!(keys(&plan(state, &session.id).unwrap()), ["a"]);
    let a = task_id(&board_of(&world, &session).unwrap(), "a");
    let root = Arc::clone(&live(state).get(&session.id).unwrap().root);
    state
        .db()
        .conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_done BEFORE UPDATE ON agent_board_tasks WHEN NEW.status = 'done'
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let result = node_result(
        ChildEnd::Completed,
        false,
        "report",
        "run",
        Some("child"),
        1,
        RunFacts::default(),
    );
    assert!(record_node(state, &session.id, &root, &a, None, &result).is_err());
    assert!(!live(state).get(&session.id).unwrap().nodes.contains_key(&a));
    let board = board_of(&world, &session).unwrap();
    assert_eq!(status_of(&board, "a"), BoardTaskStatus::Failed);
    let error = board.stages[0].tasks[0].error.clone().unwrap_or_default();
    assert!(error.contains("disk full"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn node_output_json_and_downstream_brief_carry_host_facts_even_when_model_lies() {
    let world = world(|_, request| {
        if !is_subagent(request) {
            return text_answer("unused");
        }
        let brief = last_user_text(request);
        if brief.contains("Task: Producer") {
            if !has_tool_result(request) {
                return call_answer(
                    "tc_write",
                    "write_file",
                    &json!({"path": "a.txt", "content": "line1\nline2\n"}).to_string(),
                );
            }
            // Model claims something completely different from what the journal recorded.
            return text_answer("I edited z.txt and ran cargo test with 0 errors.");
        }
        text_answer("consumer done")
    });
    let folder = TempDir::new("board-facts");
    let session = chat(&world, ToolApproval::AutoAll, Some(folder.path()));
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto",
        "stages": [{"title": "One", "tasks": [
            {"key": "p", "title": "Producer", "function": "implementer", "writes": ["a.txt"]},
            {"key": "c", "title": "Consumer", "function": "reviewer", "depends_on": ["p"]}
        ]}]
    }))
    .unwrap();
    replace_and_start(&world.state, &session.id, draft)
        .await
        .unwrap();
    wait_until("the board finishes", || {
        board_of(&world, &session).is_some_and(|board| board.status == BoardStatus::Done)
    })
    .await;

    let view = agent_board_get(&world.state, &session.id).unwrap().unwrap();
    let producer = &view.board.stages[0].tasks[0];
    let parsed: NodeOutput =
        serde_json::from_str(producer.output_json.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.end, NodeEndReason::Completed);
    assert!(!parsed.end.is_partial());
    assert_eq!(parsed.attempt, 1);
    assert!(parsed.session_id.is_some());
    assert_eq!(parsed.facts.changed_files.len(), 1);
    assert_eq!(parsed.facts.changed_files[0].path, "a.txt");
    assert!(parsed.facts.commands.is_none());

    let consumer_req = world
        .upstream
        .requests()
        .into_iter()
        .find(|r| is_subagent(r) && last_user_text(r).contains("Task: Consumer"))
        .unwrap();
    let consumer_brief = last_user_text(&consumer_req);
    assert!(consumer_brief.contains("<node_facts source=\"node:p\""));
    assert!(consumer_brief.contains("a.txt (create +2 -0)"));
    // Facts block must NOT parrot the model's false claim about z.txt or shell commands.
    let facts_slice = &consumer_brief[consumer_brief
        .find("<node_facts source=\"node:p\"")
        .unwrap()
        ..consumer_brief.find("</node_facts>").unwrap()];
    assert!(!facts_slice.contains("z.txt"));
    assert!(!facts_slice.contains("Commands:"));
}
