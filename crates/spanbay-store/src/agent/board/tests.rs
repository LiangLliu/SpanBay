//! The run board and the attention feed: lanes, seen marks, unseen runs, pending changes of a run
//! and of abandoned branches, per-currency costs, run extras, the last answer and sub-agent
//! counts.

use super::*;
use crate::agent::test_support::*;
use crate::{agent, write};
use rusqlite::Connection;
use spanbay_model::agent::CurrencyCost;

/// A top-level run of `session_id` that ended at `finished_at_ms` (`None`: no end recorded).
fn ended(
    id: &str,
    session_id: &str,
    status: AgentRunStatus,
    started_at_ms: i64,
    finished_at_ms: Option<i64>,
) -> AgentRunSummary {
    AgentRunSummary {
        finished_at_ms,
        ..run(id, session_id, status, started_at_ms)
    }
}

/// A sub-agent run of `parent` in `session_id`.
fn child(id: &str, session_id: &str, parent: &str, status: AgentRunStatus) -> AgentRunSummary {
    AgentRunSummary {
        kind: AgentRunKind::Subagent,
        parent_run_id: Some(parent.to_owned()),
        ..run(id, session_id, status, 1)
    }
}

fn insert(store: &Connection, runs: &[AgentRunSummary]) {
    for run in runs {
        write(store, |tx| agent::insert_agent_run(tx, run)).unwrap();
    }
}

/// A session `id` that `parent` spawned.
fn sub_session(store: &Connection, id: &str, parent: &str) {
    let mut sub = session(id, 1);
    sub.parent_session_id = Some(parent.to_owned());
    write(store, |tx| agent::save_agent_session(tx, &sub)).unwrap();
}

fn seen_at(store: &Connection, run_id: &str) -> Option<i64> {
    agent::agent_run_extras(store, &[run_id.to_owned()]).unwrap()[run_id].seen_at_ms
}

#[test]
fn the_board_lanes_hold_top_level_runs_in_their_own_orders() {
    let store = store_with(&["s"]);
    insert(
        &store,
        &[
            run("q1", "s", AgentRunStatus::Queued, 10),
            run("r1", "s", AgentRunStatus::Running, 20),
            run("w1", "s", AgentRunStatus::WaitingApproval, 30),
            run("w2", "s", AgentRunStatus::WaitingApproval, 5),
            ended("c1", "s", AgentRunStatus::Completed, 1, Some(100)),
            ended("c2", "s", AgentRunStatus::Failed, 50, None),
            ended("done1", "s", AgentRunStatus::Completed, 1, Some(200)),
            ended("done2", "s", AgentRunStatus::Cancelled, 1, Some(150)),
            ended("done3", "s", AgentRunStatus::Completed, 1, Some(180)),
            ended("old", "s", AgentRunStatus::Completed, 1, Some(20)),
        ],
    );
    insert(
        &store,
        &[
            child("sub1", "s", "r1", AgentRunStatus::Running),
            child("sub2", "s", "r1", AgentRunStatus::Completed),
            AgentRunSummary {
                kind: AgentRunKind::Background,
                ..ended("bg", "s", AgentRunStatus::Completed, 1, Some(300))
            },
        ],
    );
    for id in ["done1", "done2", "done3", "old"] {
        assert!(write(&store, |tx| agent::mark_agent_run_seen(tx, id, 400)).unwrap());
    }

    let board = agent::list_board_run_ids(&store, 100, 2).unwrap();
    assert_eq!(board.running, ["r1", "q1"]);
    assert_eq!(board.waiting, ["w2", "w1"]);
    // Ordered by end time, or start time while a run has none.
    assert_eq!(board.unseen, ["c1", "c2"]);
    // `old` ended before `since_ms`; `done2` is past `done_limit`.
    assert_eq!(board.done, ["done1", "done3"]);
}

#[test]
fn the_unseen_lane_holds_exactly_the_runs_that_are_not_active() {
    let store = store_with(&["s"]);
    let statuses = [
        AgentRunStatus::Queued,
        AgentRunStatus::Running,
        AgentRunStatus::WaitingApproval,
        AgentRunStatus::Completed,
        AgentRunStatus::Failed,
        AgentRunStatus::Cancelled,
        AgentRunStatus::Interrupted,
    ];
    for status in statuses {
        write(&store, |tx| {
            agent::insert_agent_run(tx, &run(status.as_str(), "s", status, 1))
        })
        .unwrap();
    }
    let ended_ids: Vec<String> = statuses
        .iter()
        .filter(|status| !status.is_active())
        .map(|status| status.as_str().to_owned())
        .collect();
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };

    let board = agent::list_board_run_ids(&store, 0, 100).unwrap();
    assert_eq!(sorted(board.unseen), sorted(ended_ids.clone()));
    assert_eq!(
        sorted(
            agent::list_unseen_agent_runs(&store)
                .unwrap()
                .into_iter()
                .map(|run| run.run_id)
                .collect()
        ),
        sorted(ended_ids.clone())
    );
    assert_eq!(
        write(&store, |tx| agent::mark_agent_runs_seen(tx, "s", 5)).unwrap(),
        ended_ids.len()
    );
    let board = agent::list_board_run_ids(&store, 0, 100).unwrap();
    assert_eq!(sorted(board.done), sorted(ended_ids));
    assert_eq!(board.running.len() + board.waiting.len(), 3);
}

#[test]
fn seen_marks_cover_sub_agent_chats_and_skip_active_runs() {
    let store = store_with(&["s", "other"]);
    sub_session(&store, "sub", "s");
    insert(
        &store,
        &[
            run("a", "s", AgentRunStatus::Completed, 1),
            run("b", "s", AgentRunStatus::Running, 2),
            run("c", "sub", AgentRunStatus::Failed, 3),
            run("d", "other", AgentRunStatus::Completed, 4),
        ],
    );

    assert_eq!(
        write(&store, |tx| agent::mark_agent_runs_seen(tx, "s", 9)).unwrap(),
        2
    );
    assert_eq!(
        write(&store, |tx| agent::mark_agent_runs_seen(tx, "s", 10)).unwrap(),
        0
    );
    assert_eq!(
        (
            seen_at(&store, "a"),
            seen_at(&store, "b"),
            seen_at(&store, "c"),
            seen_at(&store, "d")
        ),
        (Some(9), None, Some(9), None)
    );

    assert!(!write(&store, |tx| agent::mark_agent_run_seen(tx, "b", 11)).unwrap());
    assert!(write(&store, |tx| agent::mark_agent_run_seen(tx, "d", 12)).unwrap());
    assert!(!write(&store, |tx| agent::mark_agent_run_seen(tx, "d", 13)).unwrap());
    assert_eq!(seen_at(&store, "d"), Some(12));
}

#[test]
fn unseen_runs_are_ended_top_level_runs_oldest_first() {
    let store = store_with(&["s", "t"]);
    insert(
        &store,
        &[
            run("m2", "s", AgentRunStatus::Completed, 20),
            run("m1", "t", AgentRunStatus::Failed, 10),
            run("active", "s", AgentRunStatus::Running, 1),
            run("seen", "s", AgentRunStatus::Completed, 2),
            child("sub", "s", "m2", AgentRunStatus::Completed),
        ],
    );
    write(&store, |tx| agent::mark_agent_run_seen(tx, "seen", 3)).unwrap();

    let unseen: Vec<(String, String)> = agent::list_unseen_agent_runs(&store)
        .unwrap()
        .into_iter()
        .map(|run| (run.run_id, run.session_id))
        .collect();
    assert_eq!(
        unseen,
        [
            ("m1".to_owned(), "t".to_owned()),
            ("m2".to_owned(), "s".to_owned())
        ]
    );
}

#[test]
fn pending_changes_count_distinct_files_of_a_run_and_its_sub_agents() {
    let store = store_with(&["s"]);
    insert(
        &store,
        &[
            run("p", "s", AgentRunStatus::Completed, 1),
            run("o", "s", AgentRunStatus::Completed, 1),
            child("c", "s", "p", AgentRunStatus::Completed),
        ],
    );
    let at = |id: &str, run_id: &str, path: &str, status, added, removed| FileChange {
        path: path.to_owned(),
        added,
        removed,
        ..change("s", id, run_id, status)
    };
    for change in [
        at("x1", "p", "x.rs", FileChangeStatus::Pending, 3, 1),
        at("x2", "p", "x.rs", FileChangeStatus::Conflict, 2, 2),
        at("y", "c", "y.rs", FileChangeStatus::Pending, 1, 0),
        at("z", "p", "z.rs", FileChangeStatus::Kept, 9, 9),
        at("w", "o", "w.rs", FileChangeStatus::Pending, 9, 9),
    ] {
        write(&store, |tx| agent::insert_file_change(tx, &change)).unwrap();
    }

    let pending = agent::agent_pending_changes(&store, "p").unwrap();
    assert_eq!((pending.files, pending.added, pending.removed), (2, 6, 3));
    assert_eq!(
        agent::agent_pending_changes(&store, "ghost").unwrap(),
        crate::agent::PendingChanges::default()
    );
}

#[test]
fn costs_group_by_currency_and_a_run_without_one_counts_as_usd() {
    let store = store_with(&["s", "o"]);
    sub_session(&store, "sub", "s");
    let priced = |id: &str, session_id: &str, started: i64, cost: i64, currency: Option<&str>| {
        AgentRunSummary {
            cost_micro_usd: cost,
            cost_currency: currency.map(str::to_owned),
            ..run(id, session_id, AgentRunStatus::Completed, started)
        }
    };
    insert(
        &store,
        &[
            priced("a", "s", 10, 100, None),
            priced("b", "s", 20, 50, Some("USD")),
            priced("c", "s", 30, 7, Some("CNY")),
            priced("z", "s", 40, 0, Some("EUR")),
            priced("o1", "o", 50, 1000, Some("USD")),
        ],
    );
    insert(
        &store,
        &[AgentRunSummary {
            kind: AgentRunKind::Subagent,
            parent_run_id: Some("a".to_owned()),
            ..priced("k", "sub", 5, 5, Some("CNY"))
        }],
    );

    let total = |currency: &str, cost_micro| CurrencyCost {
        currency: currency.to_owned(),
        cost_micro,
    };
    assert_eq!(
        agent::agent_cost_since(&store, 10).unwrap(),
        [total("CNY", 7), total("USD", 1150)]
    );
    let cost = |currency: &str, cost_micro| CurrencyCost {
        currency: currency.to_owned(),
        cost_micro,
    };
    assert_eq!(
        agent::agent_session_cost_by_currency(&store, "s").unwrap(),
        [cost("CNY", 12), cost("USD", 150)]
    );
}

#[test]
fn run_extras_keep_a_known_currency_and_a_timed_out_approval() {
    let store = store_with(&["s"]);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r", "s", AgentRunStatus::Running, 1))
    })
    .unwrap();
    let extras = |store: &Connection| {
        agent::agent_run_extras(store, &["r".to_owned()]).unwrap()["r"].clone()
    };

    write(&store, |tx| {
        agent::set_agent_run_extras(tx, "r", Some("CNY"), 10, true)
    })
    .unwrap();
    write(&store, |tx| {
        agent::set_agent_run_extras(tx, "r", None, 20, false)
    })
    .unwrap();
    let kept = extras(&store);
    assert_eq!(
        (
            kept.cost_currency.as_deref(),
            kept.awake_ms,
            kept.approval_timed_out
        ),
        (Some("CNY"), 20, true)
    );

    write(&store, |tx| {
        agent::set_agent_run_extras(tx, "r", Some("USD"), u64::MAX, false)
    })
    .unwrap();
    let saturated = extras(&store);
    assert_eq!(
        (saturated.cost_currency.as_deref(), saturated.awake_ms),
        (Some("USD"), u64::try_from(i64::MAX).unwrap())
    );
    assert!(
        agent::agent_run_extras(&store, &["ghost".to_owned()])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_last_answer_skips_unfinished_rows_and_answers_without_text() {
    let store = store_with(&["s"]);
    let of_run = |message: AgentMessage| AgentMessage {
        run_id: Some("r".to_owned()),
        ..message
    };
    write(&store, |tx| {
        agent::append_agent_message(tx, &of_run(message("s", "u1", "question", 1)))
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &of_run(assistant("s", "a1", "\nFirst answer\nmore", 2)))
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &of_run(assistant_calling("s", "a2", &[("c1", "t")], 3)))
    })
    .unwrap();
    write(&store, |tx| {
        agent::upsert_partial_assistant(tx, "s", "r", "a3", vec![HubPart::text("streaming")])
    })
    .unwrap();

    assert_eq!(
        agent::agent_run_last_answer(&store, "r", 100)
            .unwrap()
            .as_deref(),
        Some("First answer")
    );
    assert_eq!(
        agent::agent_run_last_answer(&store, "ghost", 100).unwrap(),
        None
    );
}

#[test]
fn sub_agent_counts_are_per_parent_run() {
    let store = store_with(&["s"]);
    insert(
        &store,
        &[
            run("p1", "s", AgentRunStatus::Completed, 1),
            run("p2", "s", AgentRunStatus::Completed, 1),
            run("p3", "s", AgentRunStatus::Completed, 1),
        ],
    );
    insert(
        &store,
        &[
            child("c1", "s", "p1", AgentRunStatus::Completed),
            child("c2", "s", "p1", AgentRunStatus::Failed),
            child("c3", "s", "p2", AgentRunStatus::Completed),
        ],
    );

    let counts =
        super::agent_subagent_counts(&store, &["p1".to_owned(), "p2".to_owned(), "p3".to_owned()])
            .unwrap();
    assert_eq!(
        counts,
        std::collections::HashMap::from([("p1".to_owned(), 2), ("p2".to_owned(), 1)])
    );
}

#[test]
fn the_first_line_is_the_first_non_empty_line_of_the_text() {
    let parts = serde_json::to_string(&vec![HubPart::text(
        "\n  \nDone: wrote the file.\nSecond line",
    )])
    .unwrap_or_default();
    assert_eq!(
        first_line_of(&parts, 100).as_deref(),
        Some("Done: wrote the file.")
    );
    assert_eq!(first_line_of(&parts, 4).as_deref(), Some("Done"));
    assert_eq!(first_line_of("[]", 10), None);
}

#[test]
#[allow(clippy::unwrap_used)]
fn batched_board_and_message_queries_match_single_row_queries() {
    use spanbay_model::agent::{
        AgentMessage, AgentMessageMeta, AgentRole, AgentRunKind, AgentRunStatus, AgentRunSummary,
    };
    use spanbay_model::hub::HubUsage;

    let store = Db::open_in_memory().unwrap().conn().unwrap();
    store
        .execute_batch(
            "INSERT INTO agent_sessions (id, title, workspace_dir, permission_mode, updated_at_ms, created_at_ms)
             VALUES ('s-1', 'Board test', '/tmp/ws', 'ask', 1000, 1000);",
        )
        .unwrap();
    let run = AgentRunSummary {
        run_id: "r-1".into(),
        session_id: "s-1".into(),
        parent_run_id: None,
        parent_call_id: None,
        kind: AgentRunKind::Main,
        role: None,
        status: AgentRunStatus::Completed,
        model_label: "m".into(),
        target: None,
        iterations: 1,
        usage: HubUsage::default(),
        cost_micro_usd: 0,
        cost_currency: None,
        started_at_ms: 1_000,
        finished_at_ms: Some(2_000),
        last_event_ms: Some(2_000),
        last_step: None,
        stop_reason: None,
        error_kind: None,
        error: None,
        failure: None,
        last_seq: 0,
        cap_inapplicable: None,
        status_detail: None,
    };
    write(&store, |tx| agent::insert_agent_run(tx, &run)).unwrap();
    let child = AgentRunSummary {
        run_id: "r-child".into(),
        parent_run_id: Some("r-1".into()),
        kind: AgentRunKind::Subagent,
        ..run.clone()
    };
    write(&store, |tx| agent::insert_agent_run(tx, &child)).unwrap();
    store
        .execute_batch(
            "INSERT INTO agent_file_changes (id, session_id, run_id, call_id, folder, path, kind, status, added, removed, created_ms)
             VALUES ('fc-1', 's-1', 'r-child', 'c-1', '/tmp/ws', 'src/lib.rs', 'edit', 'pending', 7, 2, 1500);",
        )
        .unwrap();
    let _ = write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &AgentMessage {
                id: "m-u".into(),
                session_id: "s-1".into(),
                seq: 0,
                role: AgentRole::User,
                parts: vec![HubPart::text("Fix bug")],
                usage: None,
                model: None,
                error: None,
                run_id: None,
                parent_id: None,
                branch_index: 0,
                partial: false,
                cost_micro_usd: 0,
                cost_currency: None,
                meta: AgentMessageMeta::default(),
                branch_siblings: Vec::new(),
                attachments: Vec::new(),
                created_at_ms: 1_000,
            },
        )
    })
    .unwrap();
    let (_, tool_msg) = write(&store, |tx| {
        agent::append_assistant_with_pending_results(
            tx,
            &AgentMessage {
                id: "m-a".into(),
                session_id: "s-1".into(),
                seq: 0,
                role: AgentRole::Assistant,
                parts: vec![
                    HubPart::text("Working on it"),
                    HubPart::ToolCall {
                        id: "tc-1".into(),
                        name: "read_file".into(),
                        arguments: "{}".into(),
                        signature: None,
                        origin: None,
                    },
                    HubPart::ToolCall {
                        id: "tc-2".into(),
                        name: "grep".into(),
                        arguments: "{}".into(),
                        signature: None,
                        origin: None,
                    },
                ],
                usage: None,
                model: Some("m".into()),
                error: None,
                run_id: Some("r-1".into()),
                parent_id: None,
                branch_index: 0,
                partial: false,
                cost_micro_usd: 0,
                cost_currency: None,
                meta: AgentMessageMeta::default(),
                branch_siblings: Vec::new(),
                attachments: Vec::new(),
                created_at_ms: 1_100,
            },
            &AgentMessage {
                id: "m-t".into(),
                session_id: "s-1".into(),
                seq: 0,
                role: AgentRole::Tool,
                parts: Vec::new(),
                usage: None,
                model: None,
                error: None,
                run_id: Some("r-1".into()),
                parent_id: None,
                branch_index: 0,
                partial: false,
                cost_micro_usd: 0,
                cost_currency: None,
                meta: AgentMessageMeta::default(),
                branch_siblings: Vec::new(),
                attachments: Vec::new(),
                created_at_ms: 1_101,
            },
        )
    })
    .unwrap();
    let r1 = HubPart::ToolResult {
        call_id: "tc-1".into(),
        name: Some("read_file".into()),
        content: vec![HubPart::text("ok-1")],
        is_error: false,
    };
    let r2 = HubPart::ToolResult {
        call_id: "tc-2".into(),
        name: Some("grep".into()),
        content: vec![HubPart::text("ok-2")],
        is_error: false,
    };
    assert_eq!(
        write(&store, |tx| agent::update_tool_result_parts(
            tx,
            &tool_msg.id,
            &[("tc-1", &r1), ("tc-2", &r2)]
        ))
        .unwrap(),
        2
    );

    let ids = vec!["r-1".to_owned()];
    assert_eq!(
        agent::agent_pending_changes_batch(&store, &ids)
            .unwrap()
            .get("r-1")
            .copied(),
        Some(agent::agent_pending_changes(&store, "r-1").unwrap())
    );
    assert_eq!(
        agent::agent_run_last_answers(&store, &ids, 100)
            .unwrap()
            .get("r-1")
            .cloned(),
        agent::agent_run_last_answer(&store, "r-1", 100).unwrap()
    );
    let meta = agent::agent_session_board_meta(&store, &["s-1".to_owned()]).unwrap();
    assert_eq!(meta["s-1"].title, "Board test");
    assert_eq!(meta["s-1"].workspace_dir.as_deref(), Some("/tmp/ws"));
    let scoped = agent::list_run_messages_with_prompt(&store, "s-1", "r-1", 1_000).unwrap();
    assert_eq!(scoped.len(), 3);
    assert_eq!(scoped[0].id, "m-u");
}
