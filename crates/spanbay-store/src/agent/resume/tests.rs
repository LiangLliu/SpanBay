//! Stored gates, steers and started marks: what a resume after a restart can rely on.

use serde_json::json;

use spanbay_model::agent::board::{
    BoardCaps, BoardDraft, BoardOrigin, BoardStageDraft, BoardTaskDraft, BoardTaskStatus,
};
use spanbay_model::agent::resume::{
    PendingGate, PendingGateKind, PendingGateStatus, ReplayClass, ResumeState, RunCounters,
};
use spanbay_model::agent::roles::NodeFunction;
use spanbay_model::agent::{QueuedContent, TaskNodeKind};

use crate::agent::test_support::*;
use crate::{agent, write};

fn gate(run_id: &str, gate_id: &str, kind: PendingGateKind) -> PendingGate {
    PendingGate {
        run_id: run_id.to_owned(),
        gate_id: gate_id.to_owned(),
        session_id: "a".to_owned(),
        call_id: Some(gate_id.to_owned()),
        kind,
        payload: json!({"card": gate_id}),
        card_digest: "d".to_owned(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1,
        answered_ms: None,
    }
}

fn store_with_run(status: AgentRunStatus) -> crate::DbConn {
    let store = store_with(&["a"]);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r", "a", status, 1))
    })
    .unwrap();
    store
}

#[test]
fn an_answer_reaches_only_the_open_gate_of_its_kind_and_only_once() {
    let store = store_with_run(AgentRunStatus::Interrupted);
    write(&store, |tx| {
        agent::open_pending_gate(tx, &gate("r", "c1", PendingGateKind::Approval))?;
        agent::open_pending_gate(tx, &gate("r", "c2", PendingGateKind::Approval))
    })
    .unwrap();
    let answer = |gate_id: &str, kind| {
        write(&store, |tx| {
            agent::answer_pending_gate(tx, "r", gate_id, kind, &json!({"allow": true}))
        })
        .unwrap()
    };
    // A question answer never lands on an approval.
    assert!(!answer("c1", PendingGateKind::Question));
    assert!(answer("c1", PendingGateKind::Approval));
    // The second answer of the same gate is stale.
    assert!(!answer("c1", PendingGateKind::Approval));
    // The other approval of the same turn is still open and takes its own answer.
    let open: Vec<String> = agent::restored_gates(&store, Some("a"))
        .unwrap()
        .into_iter()
        .map(|gate| gate.gate_id)
        .collect();
    assert_eq!(open, ["c2"]);
    assert!(answer("c2", PendingGateKind::Approval));
    let first = agent::get_pending_gate(&store, "r", "c1").unwrap().unwrap();
    assert_eq!(first.status, PendingGateStatus::Answered);
    assert_eq!(first.answer, Some(json!({"allow": true})));
    // Closing removes the row; closed gates cannot be answered or closed twice.
    assert!(write(&store, |tx| agent::close_pending_gate(tx, "r", "c1")).unwrap());
    assert!(
        agent::get_pending_gate(&store, "r", "c1")
            .unwrap()
            .is_none()
    );
    assert!(!answer("c1", PendingGateKind::Approval));
    assert!(!write(&store, |tx| agent::close_pending_gate(tx, "r", "c1")).unwrap());
}

#[test]
fn only_gates_of_ended_runs_are_listed_as_restored_and_a_new_message_supersedes_them() {
    let store = store_with(&["a", "trashed"]);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r", "a", AgentRunStatus::Interrupted, 1))?;
        agent::insert_agent_run(tx, &run("live", "a", AgentRunStatus::Running, 2))?;
        agent::insert_agent_run(tx, &run("r-del", "trashed", AgentRunStatus::Interrupted, 3))?;
        agent::open_pending_gate(tx, &gate("r", "old", PendingGateKind::Question))?;
        agent::open_pending_gate(tx, &gate("live", "now", PendingGateKind::Approval))?;
        let mut deleted_gate = gate("r-del", "gone", PendingGateKind::Approval);
        deleted_gate.session_id = "trashed".to_owned();
        agent::open_pending_gate(tx, &deleted_gate)?;
        agent::soft_delete_session(tx, "trashed", 10).map(drop)
    })
    .unwrap();
    let listed = agent::restored_gates(&store, None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].gate_id, "old");
    let superseded = write(&store, |tx| agent::supersede_session_gates(tx, "a")).unwrap();
    assert_eq!(superseded, 1, "the live run's own gate stays open");
    assert!(
        agent::get_pending_gate(&store, "r", "old")
            .unwrap()
            .is_none()
    );
    assert!(agent::restored_gates(&store, None).unwrap().is_empty());
    assert_eq!(
        agent::get_pending_gate(&store, "live", "now")
            .unwrap()
            .unwrap()
            .status,
        PendingGateStatus::Open
    );
}

#[test]
fn steers_a_run_did_not_take_go_to_the_front_of_the_queue_in_the_order_sent() {
    let store = store_with_run(AgentRunStatus::Running);
    let content = |text: &str| QueuedContent::from(vec![HubPart::text(text)]);
    write(&store, |tx| {
        agent::add_queued_turn(tx, "a", &content("queued")).map(drop)
    })
    .unwrap();
    let first = write(&store, |tx| agent::push_steer(tx, "r", "a", &content("s1"))).unwrap();
    write(&store, |tx| agent::push_steer(tx, "r", "a", &content("s2"))).unwrap();
    // A taken steer is gone before the rest are released.
    assert!(write(&store, |tx| agent::delete_steer(tx, &first)).unwrap());
    write(&store, |tx| agent::push_steer(tx, "r", "a", &content("s3"))).unwrap();
    let released = write(&store, |tx| agent::release_steers(tx, "r")).unwrap();
    assert_eq!(released, 2);
    let texts: Vec<String> = agent::list_queue(&store, "a")
        .unwrap()
        .into_iter()
        .map(|turn| spanbay_model::hub::text_of(&turn.parts))
        .collect();
    assert_eq!(texts, ["s2", "s3", "queued"]);
    assert!(agent::list_steers(&store, "r").unwrap().is_empty());
}

#[test]
fn a_resume_takes_the_steers_and_the_run_can_be_claimed_only_once() {
    let store = store_with_run(AgentRunStatus::Interrupted);
    let content = QueuedContent::from(vec![HubPart::text("go on")]);
    write(&store, |tx| {
        agent::push_steer(tx, "r", "a", &content)?;
        agent::insert_agent_run(tx, &run("r2", "a", AgentRunStatus::Queued, 2))
    })
    .unwrap();
    let claim = || {
        write(&store, |tx| {
            agent::switch_resume_state(tx, "r", ResumeState::Resumable, ResumeState::Resumed, None)
        })
        .unwrap()
    };
    assert!(!claim(), "an unjudged run is not resumable");
    write(&store, |tx| {
        agent::switch_resume_state(tx, "r", ResumeState::None, ResumeState::Resumable, None)
    })
    .unwrap();
    assert!(claim());
    assert!(!claim(), "a second resume of the same run is refused");
    let counters = RunCounters {
        resumes: 1,
        ..RunCounters::default()
    };
    write(&store, |tx| {
        agent::resume_from(tx, "r2", "r", &counters)?;
        agent::move_steers(tx, "r", "r2")
    })
    .unwrap();
    assert_eq!(agent::list_steers(&store, "r2").unwrap().len(), 1);
    let (stored, format) = agent::run_counters(&store, "r2").unwrap().unwrap();
    assert_eq!(stored, counters);
    assert_eq!(format, spanbay_model::agent::resume::RESUME_FORMAT);
}

#[test]
fn a_call_counts_as_started_only_once_marked_and_keeps_its_replay_class() {
    let store = store_with_run(AgentRunStatus::Running);
    write(&store, |tx| {
        agent::upsert_tool_call(tx, &tool_call("a", "planned", "r"))?;
        agent::upsert_tool_call(tx, &tool_call("a", "ran", "r"))?;
        agent::mark_tool_call_started(tx, "a", "ran", ReplayClass::SideEffect, 5)
    })
    .unwrap();
    // A later audit write (the final state) keeps the class.
    let mut done = tool_call("a", "ran", "r");
    done.state = "output-error".to_owned();
    write(&store, |tx| agent::upsert_tool_call(tx, &done)).unwrap();
    let starts = agent::call_starts(&store, "a", &["planned", "ran", "unknown"]).unwrap();
    let start_of = |id: &str| starts.iter().find(|(call, _)| call == id).map(|(_, s)| *s);
    let planned = start_of("planned").unwrap();
    assert!(!planned.started);
    let ran = start_of("ran").unwrap();
    assert!(ran.started);
    assert_eq!(ran.replay, Some(ReplayClass::SideEffect));
    assert_eq!(start_of("unknown"), None);
}

#[test]
fn drop_trailing_partials_removes_only_target_runs_partials_after_last_complete() {
    let store = store_with(&["a", "empty"]);
    let msg = |session_id: &str, id: &str, run_id: &str, partial: bool, at: i64| AgentMessage {
        run_id: Some(run_id.to_owned()),
        partial,
        ..assistant(session_id, id, id, at)
    };
    write(&store, |tx| {
        for m in [
            msg("a", "before_complete", "r1", true, 1),
            msg("a", "complete", "r1", false, 2),
            msg("a", "other_run_trailing", "r2", true, 3),
            msg("a", "target_trailing_1", "r1", true, 4),
            msg("a", "target_trailing_2", "r1", true, 5),
            msg("empty", "no_complete_r1", "r1", true, 1),
            msg("empty", "no_complete_r2", "r2", true, 2),
        ] {
            agent::append_agent_message(tx, &m)?;
        }
        Ok::<_, crate::StorageError>(())
    })
    .unwrap();

    let dropped_a = write(&store, |tx| agent::drop_trailing_partials(tx, "a", "r1")).unwrap();
    assert_eq!(dropped_a, 2);
    let kept_a: Vec<String> = agent::list_agent_messages(&store, "a")
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(
        kept_a,
        ["before_complete", "complete", "other_run_trailing"]
    );

    let dropped_empty = write(&store, |tx| {
        agent::drop_trailing_partials(tx, "empty", "r1")
    })
    .unwrap();
    assert_eq!(dropped_empty, 1);
    let kept_empty: Vec<String> = agent::list_agent_messages(&store, "empty")
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(kept_empty, ["no_complete_r2"]);
}

#[test]
fn restored_board_gates_filter_by_task_status_and_new_root_replaces_old_checkpoint() {
    let store = store_with(&["a"]);
    let caps = BoardCaps {
        stages: 10,
        nodes: 50,
    };
    let cases = [
        ("pending", BoardTaskStatus::Pending, true),
        ("running", BoardTaskStatus::Running, true),
        ("paused", BoardTaskStatus::Paused, true),
        ("done", BoardTaskStatus::Done, false),
        ("failed", BoardTaskStatus::Failed, false),
        ("cancelled", BoardTaskStatus::Cancelled, false),
        ("skipped", BoardTaskStatus::Skipped, false),
    ];
    let tasks: Vec<BoardTaskDraft> = cases
        .iter()
        .map(|(key, _, _)| BoardTaskDraft {
            key: (*key).to_owned(),
            title: format!("Gate {key}"),
            brief: String::new(),
            function: NodeFunction::Reviewer,
            model_role: None,
            kind: Some(TaskNodeKind::Gate),
            depends_on: Vec::new(),
            writes: Vec::new(),
        })
        .collect();
    let draft = BoardDraft {
        title: "Board".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages: vec![BoardStageDraft {
            title: "Stage".to_owned(),
            tasks,
        }],
    };
    let board = write(&store, |tx| {
        agent::insert_agent_run(tx, &run("root1", "a", AgentRunStatus::Interrupted, 1))?;
        agent::insert_agent_run(tx, &run("root2", "a", AgentRunStatus::Interrupted, 2))?;
        agent::replace_board(tx, "a", &draft, caps, 1)
    })
    .unwrap();
    let task_by_key = |key: &str| {
        board.stages[0]
            .tasks
            .iter()
            .find(|t| t.key == key)
            .unwrap()
            .id
            .clone()
    };
    write(&store, |tx| {
        for (key, status, _) in cases {
            let tid = task_by_key(key);
            agent::set_board_task_status(tx, &tid, status, 2)?;
            let mut g = gate("root1", &tid, PendingGateKind::BoardNode);
            g.call_id = None;
            agent::open_pending_gate(tx, &g)?;
        }
        Ok::<_, crate::StorageError>(())
    })
    .unwrap();

    let listed: Vec<String> = agent::restored_gates(&store, Some("a"))
        .unwrap()
        .into_iter()
        .map(|g| g.gate_id)
        .collect();
    for (key, _, expect_visible) in cases {
        let tid = task_by_key(key);
        assert_eq!(
            listed.contains(&tid),
            expect_visible,
            "board gate status {key}"
        );
    }

    // Opening a new root's board_node gate removes the old root's board_node row for the same
    // task id, without touching an unrelated approval gate sharing that gate_id string.
    let pending_tid = task_by_key("pending");
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("other", "a", AgentRunStatus::Interrupted, 3))?;
        agent::open_pending_gate(tx, &gate("other", &pending_tid, PendingGateKind::Approval))?;
        let mut replacement = gate("root2", &pending_tid, PendingGateKind::BoardNode);
        replacement.call_id = None;
        agent::open_pending_gate(tx, &replacement)
    })
    .unwrap();
    assert!(
        agent::get_pending_gate(&store, "root1", &pending_tid)
            .unwrap()
            .is_none()
    );
    assert!(
        agent::get_pending_gate(&store, "root2", &pending_tid)
            .unwrap()
            .is_some()
    );
    assert!(
        agent::get_pending_gate(&store, "other", &pending_tid)
            .unwrap()
            .is_some()
    );
}

#[test]
fn dismiss_task_and_child_runs_clean_up_resumable_runs_and_gates() {
    let store = store_with(&["a", "child"]);
    let caps = BoardCaps {
        stages: 10,
        nodes: 50,
    };
    let draft = BoardDraft {
        title: "Board".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages: vec![BoardStageDraft {
            title: "Stage".to_owned(),
            tasks: vec![BoardTaskDraft {
                key: "g1".to_owned(),
                title: "Confirm".to_owned(),
                brief: String::new(),
                function: NodeFunction::Reviewer,
                model_role: None,
                kind: Some(TaskNodeKind::Gate),
                depends_on: Vec::new(),
                writes: Vec::new(),
            }],
        }],
    };
    let board = write(&store, |tx| agent::replace_board(tx, "a", &draft, caps, 1)).unwrap();
    let tid = board.stages[0].tasks[0].id.clone();

    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("root", "a", AgentRunStatus::Interrupted, 1))?;
        let mut node_run = run("node-r", "child", AgentRunStatus::Interrupted, 2);
        node_run.kind = AgentRunKind::Subagent;
        agent::insert_agent_run(tx, &node_run)?;
        agent::set_run_board_task(tx, "node-r", &tid)?;
        agent::switch_resume_state(
            tx,
            "node-r",
            ResumeState::None,
            ResumeState::Resumable,
            None,
        )?;
        let mut keep_run = run("node-keep", "child", AgentRunStatus::Completed, 3);
        keep_run.kind = AgentRunKind::Subagent;
        agent::insert_agent_run(tx, &keep_run)?;
        agent::set_run_board_task(tx, "node-keep", &tid)?;

        let mut root_gate = gate("root", &tid, PendingGateKind::BoardNode);
        root_gate.call_id = None;
        agent::open_pending_gate(tx, &root_gate)?;
        let mut node_gate = gate("node-r", "c-node", PendingGateKind::Approval);
        node_gate.session_id = "child".to_owned();
        agent::open_pending_gate(tx, &node_gate)?;

        // Sub-agent child run under parent "p1".
        agent::insert_agent_run(tx, &run("p1", "a", AgentRunStatus::Interrupted, 4))?;
        let mut sub_resumable = run("sub-1", "child", AgentRunStatus::Interrupted, 5);
        sub_resumable.kind = AgentRunKind::Subagent;
        sub_resumable.parent_run_id = Some("p1".to_owned());
        agent::insert_agent_run(tx, &sub_resumable)?;
        agent::switch_resume_state(tx, "sub-1", ResumeState::None, ResumeState::Resumable, None)?;
        let mut sub_gate = gate("sub-1", "c-sub", PendingGateKind::Question);
        sub_gate.session_id = "child".to_owned();
        agent::open_pending_gate(tx, &sub_gate)
    })
    .unwrap();

    assert_eq!(
        write(&store, |tx| agent::dismiss_task_runs(tx, &tid)).unwrap(),
        1
    );
    assert_eq!(
        agent::get_agent_run(&store, "node-r")
            .unwrap()
            .unwrap()
            .resume
            .unwrap()
            .state,
        ResumeState::Dismissed
    );
    assert!(
        agent::get_agent_run(&store, "node-keep")
            .unwrap()
            .unwrap()
            .resume
            .is_none()
    );
    assert!(
        agent::get_pending_gate(&store, "root", &tid)
            .unwrap()
            .is_none()
    );
    assert!(
        agent::get_pending_gate(&store, "node-r", "c-node")
            .unwrap()
            .is_none()
    );

    assert_eq!(
        write(&store, |tx| agent::dismiss_child_runs(tx, "p1")).unwrap(),
        1
    );
    assert_eq!(
        agent::get_agent_run(&store, "sub-1")
            .unwrap()
            .unwrap()
            .resume
            .unwrap()
            .state,
        ResumeState::Dismissed
    );
    assert!(
        agent::get_pending_gate(&store, "sub-1", "c-sub")
            .unwrap()
            .is_none()
    );
}

#[test]
fn take_run_gates_snapshots_and_deletes_live_gates_atomically() {
    let store = store_with_run(AgentRunStatus::Interrupted);
    write(&store, |tx| {
        agent::open_pending_gate(tx, &gate("r", "g1", PendingGateKind::Approval))?;
        agent::open_pending_gate(tx, &gate("r", "g2", PendingGateKind::Question))?;
        agent::answer_pending_gate(tx, "r", "g1", PendingGateKind::Approval, &json!({"ok": 1}))
            .map(drop)
    })
    .unwrap();
    let taken = write(&store, |tx| agent::take_run_gates(tx, "r")).unwrap();
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].gate_id, "g1");
    assert_eq!(taken[0].status, PendingGateStatus::Answered);
    assert_eq!(taken[1].gate_id, "g2");
    assert_eq!(taken[1].status, PendingGateStatus::Open);
    assert!(agent::run_gates(&store, "r").unwrap().is_empty());
    assert!(
        write(&store, |tx| agent::take_run_gates(tx, "r"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn pending_gate_status_values_match_table_check_constraint() {
    let store = store_with_run(AgentRunStatus::Interrupted);
    for status in [PendingGateStatus::Open, PendingGateStatus::Answered] {
        assert_eq!(PendingGateStatus::parse(status.as_str()), Some(status));
        let gid = format!("g-{}", status.as_str());
        write(&store, |tx| {
            tx.execute(
                "INSERT INTO agent_pending_gates
                 (run_id, gate_id, session_id, kind, payload_json, card_digest, status, opened_ms)
                 VALUES ('r', ?1, 'a', 'approval', '{}', 'd', ?2, 1)",
                rusqlite::params![gid, status.as_str()],
            )?;
            Ok::<_, crate::StorageError>(())
        })
        .unwrap();
    }
    for rejected in ["consumed", "timed_out", "superseded", "moot"] {
        assert_eq!(PendingGateStatus::parse(rejected), None);
        assert!(
            write(&store, |tx| {
                tx.execute(
                    "INSERT INTO agent_pending_gates
                     (run_id, gate_id, session_id, kind, payload_json, card_digest, status, opened_ms)
                     VALUES ('r', 'bad', 'a', 'approval', '{}', 'd', ?1, 1)",
                    rusqlite::params![rejected],
                )?;
                Ok::<_, crate::StorageError>(())
            })
            .is_err(),
            "DDL must reject closed status {rejected}"
        );
    }
}

#[test]
fn resume_chain_child_lookup_and_chat_runs_handle_ancestry_cross_session_cycles_and_roots() {
    let store = store_with(&["a", "b", "sub"]);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r1", "a", AgentRunStatus::Interrupted, 10))?;
        agent::insert_agent_run(tx, &run("r2", "a", AgentRunStatus::Interrupted, 20))?;
        agent::insert_agent_run(tx, &run("r3", "a", AgentRunStatus::Completed, 30))?;
        agent::resume_from(tx, "r2", "r1", &RunCounters::default())?;
        agent::resume_from(tx, "r3", "r2", &RunCounters::default())?;

        // A board background root started after r3 must not shadow chat runs.
        let mut bg = run("bg", "a", AgentRunStatus::Interrupted, 40);
        bg.kind = AgentRunKind::Background;
        agent::insert_agent_run(tx, &bg)?;

        // Cross-session link must stop before entering another session.
        agent::insert_agent_run(tx, &run("rb", "b", AgentRunStatus::Interrupted, 50))?;
        agent::resume_from(tx, "rb", "r1", &RunCounters::default())?;

        // Cycle must terminate cleanly.
        agent::insert_agent_run(tx, &run("c1", "b", AgentRunStatus::Interrupted, 60))?;
        agent::insert_agent_run(tx, &run("c2", "b", AgentRunStatus::Interrupted, 70))?;
        agent::resume_from(tx, "c2", "c1", &RunCounters::default())?;
        agent::resume_from(tx, "c1", "c2", &RunCounters::default())?;

        // Child run spawned by r1 should be found via r3's resume chain.
        let mut child = run("sub-r", "sub", AgentRunStatus::Interrupted, 15);
        child.kind = AgentRunKind::Subagent;
        child.parent_run_id = Some("r1".to_owned());
        child.parent_call_id = Some("call-task".to_owned());
        agent::insert_agent_run(tx, &child)
    })
    .unwrap();

    let chain = agent::resume_chain_run_ids(&store, "r3").unwrap();
    assert_eq!(chain, ["r3", "r2", "r1"]);
    assert!(
        agent::resume_chain_run_ids(&store, "missing")
            .unwrap()
            .is_empty()
    );
    assert_eq!(agent::resume_chain_run_ids(&store, "rb").unwrap(), ["rb"]);
    assert_eq!(
        agent::resume_chain_run_ids(&store, "c2").unwrap(),
        ["c2", "c1"]
    );

    let found_child = agent::child_run_of_call(&store, &chain, "call-task")
        .unwrap()
        .unwrap();
    assert_eq!(found_child.run_id, "sub-r");
    assert!(
        agent::child_run_of_call(&store, &[], "call-task")
            .unwrap()
            .is_none()
    );

    let chat_runs: Vec<String> = agent::list_session_chat_runs(&store, "a", 10)
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect();
    assert_eq!(chat_runs, ["r3", "r2", "r1"]);
    let sub_runs: Vec<String> = agent::list_session_chat_runs(&store, "sub", 10)
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect();
    assert_eq!(sub_runs, ["sub-r"]);
}

#[test]
fn resumable_run_of_session_filters_by_kind_without_cross_kind_shadowing() {
    let store = store_with(&["a"]);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("main-old", "a", AgentRunStatus::Interrupted, 10))?;
        agent::switch_resume_state(
            tx,
            "main-old",
            ResumeState::None,
            ResumeState::Resumable,
            None,
        )?;
        // A newer resumable sub-agent and background run in the same session must not shadow Main.
        let mut sub_newer = run("sub-newer", "a", AgentRunStatus::Interrupted, 20);
        sub_newer.kind = AgentRunKind::Subagent;
        agent::insert_agent_run(tx, &sub_newer)?;
        agent::switch_resume_state(
            tx,
            "sub-newer",
            ResumeState::None,
            ResumeState::Resumable,
            None,
        )?;
        let mut bg_newest = run("bg-newest", "a", AgentRunStatus::Interrupted, 30);
        bg_newest.kind = AgentRunKind::Background;
        agent::insert_agent_run(tx, &bg_newest)?;
        agent::switch_resume_state(
            tx,
            "bg-newest",
            ResumeState::None,
            ResumeState::Resumable,
            None,
        )?;
        Ok::<_, crate::StorageError>(())
    })
    .unwrap();

    assert_eq!(
        agent::resumable_run_of_session(&store, "a", AgentRunKind::Main)
            .unwrap()
            .map(|r| r.run_id),
        Some("main-old".to_owned())
    );
    assert_eq!(
        agent::resumable_run_of_session(&store, "a", AgentRunKind::Subagent)
            .unwrap()
            .map(|r| r.run_id),
        Some("sub-newer".to_owned())
    );
    // Adding an even newer Main run must not shadow Subagent either.
    write(&store, |tx| {
        agent::insert_agent_run(
            tx,
            &run("main-newest", "a", AgentRunStatus::Interrupted, 40),
        )?;
        agent::switch_resume_state(
            tx,
            "main-newest",
            ResumeState::None,
            ResumeState::Resumable,
            None,
        )
    })
    .unwrap();
    assert_eq!(
        agent::resumable_run_of_session(&store, "a", AgentRunKind::Main)
            .unwrap()
            .map(|r| r.run_id),
        Some("main-newest".to_owned())
    );
    assert_eq!(
        agent::resumable_run_of_session(&store, "a", AgentRunKind::Subagent)
            .unwrap()
            .map(|r| r.run_id),
        Some("sub-newer".to_owned())
    );
}
