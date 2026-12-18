//! The tool-call audit, the file-change journal (applying rows, turn changes) and the global
//! per-tool policy.

use super::*;
use crate::StorageError;
use crate::agent::test_support::*;
use crate::{agent, write};
use spanbay_model::agent::AgentToolPolicy;

#[test]
fn tool_calls_upsert_in_first_seen_order_and_need_their_session() {
    let store = store_with(&["a", "b"]);

    let mut tc = tool_call("a", "c2", "r1");
    write(&store, |tx| agent::upsert_tool_call(tx, &tc)).unwrap();
    write(&store, |tx| {
        agent::upsert_tool_call(tx, &tool_call("a", "c1", "r1"))
    })
    .unwrap();
    tc.state = "approval-timed-out".to_owned();
    tc.decided_by = Some("timeout".to_owned());
    tc.decision = Some("none".to_owned());
    tc.decided_ms = Some(7);
    tc.started_ms = Some(8);
    tc.ended_ms = Some(9);
    tc.exit_code = Some(-1);
    tc.output_bytes = 1 << 40;
    tc.spill_ref = Some("tool-output/c2".to_owned());
    tc.message_id = Some("m1".to_owned());
    tc.risk = "high".to_owned();
    tc.truncated = true;
    write(&store, |tx| agent::upsert_tool_call(tx, &tc)).unwrap();
    let listed_tc = agent::list_tool_calls(&store, "a").unwrap();
    assert_eq!((&listed_tc[0], listed_tc[1].call_id.as_str()), (&tc, "c1"));
    assert!(
        write(&store, |tx| agent::upsert_tool_call(
            tx,
            &tool_call("ghost", "c", "r")
        ))
        .is_err()
    );
}

#[test]
fn a_partial_tool_call_write_keeps_the_audit_columns_and_a_later_value_wins() {
    let store = crate::test_support::memory_db();
    write(&store, |tx| agent::save_agent_session(tx, &session("a", 1))).unwrap();
    let mut full = tool_call("a", "c1", "r1");
    full.decided_by = Some("forced:production".to_owned());
    full.exit_code = Some(2);
    full.truncated = true;
    full.output_bytes = 99;
    full.spill_ref = Some("c1".to_owned());
    full.requested_ms = Some(7);
    write(&store, |tx| agent::upsert_tool_call(tx, &full)).unwrap();
    let mut partial = tool_call("a", "c1", "r1");
    partial.state = "output-available".to_owned();
    write(&store, |tx| agent::upsert_tool_call(tx, &partial)).unwrap();
    let kept = agent::get_tool_call(&store, "a", "c1").unwrap().unwrap();
    assert_eq!(kept.state, "output-available");
    assert_eq!(kept.decided_by.as_deref(), Some("forced:production"));
    assert_eq!(
        (
            kept.exit_code,
            kept.truncated,
            kept.output_bytes,
            kept.spill_ref.as_deref()
        ),
        (Some(2), true, 99, Some("c1"))
    );
    let mut later = partial;
    later.decided_by = Some("user".to_owned());
    later.output_bytes = 5;
    later.requested_ms = Some(9);
    write(&store, |tx| agent::upsert_tool_call(tx, &later)).unwrap();
    let after = agent::get_tool_call(&store, "a", "c1").unwrap().unwrap();
    assert_eq!(
        (after.decided_by.as_deref(), after.output_bytes),
        (Some("user"), 5)
    );
    // The card's first appearance is the wait's start: a later write never moves it.
    assert_eq!(after.requested_ms, Some(7));
}

#[test]
fn the_file_journal_lists_a_session_oldest_first_and_sets_status_within_it() {
    let store = store_with(&["a", "b"]);

    let mut late = change("a", "late", "r", FileChangeStatus::Pending);
    late.created_at_ms = 30;
    late.kind = FileChangeKind::Create;
    write(&store, |tx| agent::insert_file_change(tx, &late)).unwrap();
    write(&store, |tx| {
        agent::insert_file_change(tx, &change("a", "early", "r", FileChangeStatus::Pending))
    })
    .unwrap();
    write(&store, |tx| {
        agent::insert_file_change(tx, &change("b", "other", "r", FileChangeStatus::Pending))
    })
    .unwrap();
    assert!(
        write(&store, |tx| agent::insert_file_change(
            tx,
            &change("a", "early", "r", FileChangeStatus::Pending)
        ))
        .is_err()
    );
    assert_eq!(agent::list_chat_file_changes(&store, "a").unwrap()[1], late);
    assert_eq!(
        write(&store, |tx| agent::set_file_change_status(
            tx,
            "a",
            &["early".into(), "other".into()],
            FileChangeStatus::Kept
        ))
        .unwrap(),
        1
    );
    assert_eq!(
        agent::list_chat_file_changes(&store, "a").unwrap()[0].status,
        FileChangeStatus::Kept
    );
    assert_eq!(
        agent::list_chat_file_changes(&store, "b").unwrap()[0].status,
        FileChangeStatus::Pending
    );
}

#[test]
fn applying_rows_are_hidden_until_finished_and_a_turn_lists_its_runs_changes() {
    let store = store_with(&["s"]);

    let mut u1 = message("s", "u1", "edit a", 1);
    u1.run_id = Some("r1".to_owned());
    write(&store, |tx| agent::append_agent_message(tx, &u1)).unwrap();
    write(&store, |tx| {
        agent::insert_file_change(
            tx,
            &change("s", "c-apply", "r1", FileChangeStatus::Applying),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::insert_file_change(tx, &change("s", "c-done", "r1", FileChangeStatus::Pending))
    })
    .unwrap();
    assert_eq!(agent::list_chat_file_changes(&store, "s").unwrap().len(), 1);
    assert_eq!(agent::list_applying_file_changes(&store).unwrap().len(), 1);
    assert!(write(&store, |tx| agent::finish_file_change(tx, "c-apply")).unwrap());
    assert_eq!(
        agent::turn_file_changes(&store, "s", "u1").unwrap().len(),
        2
    );
    assert!(write(&store, |tx| agent::delete_file_change(tx, "c-done")).unwrap());
}

#[test]
fn a_tool_policy_replaces_the_previous_one_and_its_key_is_validated() {
    let store = crate::test_support::memory_db();

    let pol = |k: &str, p| AgentToolPolicy {
        tool_key: k.to_owned(),
        policy: p,
    };
    write(&store, |tx| {
        agent::set_tool_policy(tx, &pol("shell", PermissionAction::Block))
    })
    .unwrap();
    write(&store, |tx| {
        agent::set_tool_policy(tx, &pol("shell", PermissionAction::Ask))
    })
    .unwrap();
    assert_eq!(
        agent::list_tool_policy(&store).unwrap(),
        [pol("shell", PermissionAction::Ask)]
    );
    assert!(write(&store, |tx| agent::delete_tool_policy(tx, "shell")).unwrap());
    assert!(matches!(
        write(&store, |tx| agent::set_tool_policy(
            tx,
            &pol("bad key", PermissionAction::Allow)
        )),
        Err(StorageError::InvalidAgentData { .. })
    ));
}

#[test]
fn a_chats_journal_includes_its_sub_agents_and_lookups_skip_applying_rows() {
    let store = store_with(&["a", "b"]);
    let mut sub = session("sub", 1);
    sub.parent_session_id = Some("a".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &sub)).unwrap();
    let at = |session_id: &str, id: &str, status, created_at_ms| FileChange {
        created_at_ms,
        ..change(session_id, id, "r", status)
    };
    for change in [
        at("a", "x", FileChangeStatus::Pending, 10),
        at("sub", "y", FileChangeStatus::Pending, 5),
        at("a", "z", FileChangeStatus::Applying, 1),
        at("b", "w", FileChangeStatus::Pending, 20),
    ] {
        write(&store, |tx| agent::insert_file_change(tx, &change)).unwrap();
    }
    let ids = |changes: Vec<FileChange>| -> Vec<String> {
        changes.into_iter().map(|change| change.id).collect()
    };

    assert_eq!(
        ids(agent::list_chat_file_changes(&store, "a").unwrap()),
        ["y", "x"]
    );
    assert_eq!(
        ids(agent::get_file_changes(
            &store,
            &["w".into(), "z".into(), "x".into(), "ghost".into()]
        )
        .unwrap()),
        ["x", "w"]
    );
}

#[test]
fn a_turns_changes_stop_at_the_next_turn_and_any_message_of_the_turn_finds_them() {
    let store = store_with(&["s"]);
    // Turn 1: u1 (r1) · a1 · steer s1 (r1). Turn 2: u2 (r2) · a2. Turn 3: u3 (r3).
    let mut steer = message("s", "s1", "also this", 3);
    steer.meta.steered = true;
    steer.run_id = Some("r1".to_owned());
    let with_run = |mut message: AgentMessage, run: &str| {
        message.run_id = Some(run.to_owned());
        message
    };
    for message in [
        with_run(message("s", "u1", "one", 1), "r1"),
        with_run(assistant("s", "a1", "ok", 2), "r1"),
        steer,
        with_run(message("s", "u2", "two", 4), "r2"),
        with_run(assistant("s", "a2", "ok", 5), "r2"),
        with_run(message("s", "u3", "three", 6), "r3"),
    ] {
        write(&store, |tx| agent::append_agent_message(tx, &message)).unwrap();
    }
    for (id, run) in [("c1", "r1"), ("c2", "r2"), ("c3", "r3")] {
        write(&store, |tx| {
            agent::insert_file_change(tx, &change("s", id, run, FileChangeStatus::Pending))
        })
        .unwrap();
    }
    let ids = |message_id: &str| -> Vec<String> {
        agent::turn_file_changes(&store, "s", message_id)
            .unwrap()
            .into_iter()
            .map(|change| change.id)
            .collect()
    };
    assert_eq!(ids("u1"), ["c1"]);
    // A mid-turn assistant message and a steer belong to the turn that holds them.
    assert_eq!(ids("a1"), ["c1"]);
    assert_eq!(ids("s1"), ["c1"]);
    assert_eq!(ids("a2"), ["c2"]);
    assert_eq!(ids("u3"), ["c3"]);
    assert!(ids("ghost").is_empty());
}

#[test]
fn a_runs_journal_lists_only_those_runs_of_the_chat_and_skips_applying_rows() {
    let store = store_with(&["a", "b"]);
    let at = |session: &str, id: &str, run: &str, status, created_at_ms| FileChange {
        created_at_ms,
        ..change(session, id, run, status)
    };
    for change in [
        at("a", "x", "r1", FileChangeStatus::Pending, 10),
        at("a", "y", "r2", FileChangeStatus::Kept, 5),
        at("a", "z", "r1", FileChangeStatus::Applying, 1),
        at("a", "w", "r3", FileChangeStatus::Pending, 20),
        at("b", "v", "r1", FileChangeStatus::Pending, 30),
    ] {
        write(&store, |tx| agent::insert_file_change(tx, &change)).unwrap();
    }
    let ids: Vec<String> = agent::list_runs_file_changes(&store, "a", &["r1".into(), "r2".into()])
        .unwrap()
        .into_iter()
        .map(|change| change.id)
        .collect();
    assert_eq!(ids, ["y", "x"]);
    assert!(
        agent::list_runs_file_changes(&store, "a", &[])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn run_scoped_queries_return_only_that_runs_calls_and_changes_in_order() {
    let store = store_with(&["a", "b"]);
    let mut c1 = tool_call("a", "c1", "r1");
    c1.started_ms = Some(20);
    let mut c2 = tool_call("a", "c2", "r1");
    c2.started_ms = Some(10);
    let c_other = tool_call("a", "c3", "r2");
    for call in [&c1, &c2, &c_other] {
        write(&store, |tx| agent::upsert_tool_call(tx, call)).unwrap();
    }
    let call_ids: Vec<String> = agent::list_run_tool_calls(&store, &["r1".into()])
        .unwrap()
        .into_iter()
        .map(|call| call.call_id)
        .collect();
    assert_eq!(call_ids, ["c2", "c1"]);
    let chain_calls: Vec<String> = agent::list_run_tool_calls(&store, &["r1".into(), "r2".into()])
        .unwrap()
        .into_iter()
        .map(|call| call.call_id)
        .collect();
    assert_eq!(chain_calls, ["c3", "c2", "c1"]);
    assert!(agent::list_run_tool_calls(&store, &[]).unwrap().is_empty());

    let rowid_calls: Vec<String> = agent::list_runs_tool_calls(&store, &["r1".into(), "r2".into()])
        .unwrap()
        .into_iter()
        .map(|call| call.call_id)
        .collect();
    assert_eq!(rowid_calls, ["c1", "c2", "c3"]);
    assert!(agent::list_runs_tool_calls(&store, &[]).unwrap().is_empty());

    let at = |session: &str, id: &str, run: &str, status, created_at_ms| FileChange {
        created_at_ms,
        ..change(session, id, run, status)
    };
    for change in [
        at("a", "fc1", "r1", FileChangeStatus::Pending, 20),
        at("a", "fc2", "r1", FileChangeStatus::Kept, 10),
        at("a", "fc_apply", "r1", FileChangeStatus::Applying, 5),
        at("a", "fc_other", "r2", FileChangeStatus::Pending, 15),
    ] {
        write(&store, |tx| agent::insert_file_change(tx, &change)).unwrap();
    }
    let file_ids: Vec<String> = agent::list_run_file_changes(&store, &["r1".into()])
        .unwrap()
        .into_iter()
        .map(|change| change.id)
        .collect();
    assert_eq!(file_ids, ["fc2", "fc1"]);
    let chain_files: Vec<String> =
        agent::list_run_file_changes(&store, &["r1".into(), "r2".into()])
            .unwrap()
            .into_iter()
            .map(|change| change.id)
            .collect();
    assert_eq!(chain_files, ["fc2", "fc_other", "fc1"]);
    assert!(
        agent::list_run_file_changes(&store, &[])
            .unwrap()
            .is_empty()
    );
}
