//! The linear message list: edit and retry truncate it, delete removes a message with every later
//! one.

use crate::agent::test_support::*;
use crate::{agent, write};
use spanbay_model::agent::MessageDeletion;

fn session_ids(store: &Connection, session_id: &str) -> Vec<String> {
    agent::list_agent_messages(store, session_id)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect()
}

fn append(store: &Connection, message: &AgentMessage) {
    write(store, |tx| agent::append_agent_message(tx, message)).unwrap();
}

fn in_run(message: AgentMessage, run_id: &str) -> AgentMessage {
    AgentMessage {
        run_id: Some(run_id.to_owned()),
        ..message
    }
}

#[test]
fn an_edit_truncates_from_the_edited_message_in_one_transaction() {
    let store = store_with(&["s"]);
    add_attachment(&store, "keep", "image.png");
    append(&store, &message("s", "u1", "q1", 1));
    append(&store, &in_run(assistant("s", "a1", "ans1", 2), "r1"));
    append(&store, &in_run(message("s", "u2", "q2", 3), "r2"));
    append(&store, &in_run(assistant("s", "a2", "ans2", 4), "r2"));
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r2", "s", AgentRunStatus::Completed, 3))
    })
    .unwrap();
    write(&store, |tx| {
        agent::insert_file_change(tx, &change("s", "fc2", "r2", FileChangeStatus::Pending))
    })
    .unwrap();

    // A reference to a missing attachment rolls the truncation back with the insert.
    assert!(
        write(&store, |tx| agent::edit_user_message(
            tx,
            "s",
            "u2",
            with_attachment(message("s", "x", "x", 1), "ghost").parts,
            AgentMessageMeta::default()
        ))
        .is_err()
    );
    assert_eq!(session_ids(&store, "s"), ["u1", "a1", "u2", "a2"]);

    let edited = write(&store, |tx| {
        agent::edit_user_message(
            tx,
            "s",
            "u2",
            with_attachment(message("s", "x", "q2 again", 5), "keep").parts,
            AgentMessageMeta::default(),
        )
    })
    .unwrap()
    .unwrap();
    assert_eq!(session_ids(&store, "s"), ["u1", "a1", edited.id.as_str()]);
    assert_eq!(edited.seq, 3);
    assert_eq!(links(&store, &edited.id), ["keep"]);
    assert_eq!(count(&store, "agent_messages_fts"), 3);
    // The removed turn's run and its unreviewed change stay: Keep and Undo still reach the file.
    assert!(agent::get_agent_run(&store, "r2").unwrap().is_some());
    assert_eq!(
        agent::list_chat_file_changes(&store, "s").unwrap()[0].status,
        FileChangeStatus::Pending
    );

    let mut steer = message("s", "steer", "also", 6);
    steer.meta.steered = true;
    append(&store, &steer);
    assert!(
        write(&store, |tx| agent::edit_user_message(
            tx,
            "s",
            "steer",
            vec![HubPart::text("x")],
            AgentMessageMeta::default()
        ))
        .is_err()
    );
    assert_eq!(
        write(&store, |tx| agent::edit_user_message(
            tx,
            "other",
            "u1",
            vec![HubPart::text("x")],
            AgentMessageMeta::default()
        ))
        .unwrap(),
        None
    );
}

#[test]
fn a_retry_keeps_the_turn_opener_and_drops_every_answer_after_it() {
    let store = store_with(&["s", "o"]);
    append(&store, &message("s", "u1", "q1", 1));
    append(&store, &assistant("s", "a1", "ans1", 2));
    append(&store, &message("s", "u2", "q2", 3));
    append(&store, &assistant("s", "a2", "ans2", 4));
    let mut steer = message("s", "steer", "also", 5);
    steer.meta.steered = true;
    append(&store, &steer);
    append(&store, &assistant("s", "a3", "ans3", 6));

    // A steer does not open a turn: the retry goes back to `u2`.
    let opener = write(&store, |tx| agent::prepare_retry(tx, "s", "a3"))
        .unwrap()
        .unwrap();
    assert_eq!(opener.id, "u2");
    assert_eq!(session_ids(&store, "s"), ["u1", "a1", "u2"]);
    append(&store, &assistant("s", "a2b", "again", 7));
    assert_eq!(
        agent::get_agent_message(&store, "s", "a2b")
            .unwrap()
            .unwrap()
            .seq,
        4
    );

    append(&store, &assistant("o", "orphan", "hi", 1));
    assert!(write(&store, |tx| agent::prepare_retry(tx, "o", "orphan")).is_err());
    assert_eq!(
        write(&store, |tx| agent::prepare_retry(tx, "s", "ghost")).unwrap(),
        None
    );
}

#[test]
fn deleting_a_message_removes_every_later_one_with_the_runs_left_empty() {
    let store = store_with(&["s"]);
    append(&store, &message("s", "u1", "q1", 1));
    append(&store, &in_run(assistant("s", "a1", "ans1", 2), "r1"));
    append(&store, &in_run(message("s", "u2", "q2", 3), "r2"));
    append(&store, &in_run(assistant("s", "a2", "ans2", 4), "r2"));
    for id in ["r1", "r2"] {
        write(&store, |tx| {
            agent::insert_agent_run(tx, &run(id, "s", AgentRunStatus::Completed, 1))
        })
        .unwrap();
    }
    let mut call = tool_call("s", "c2", "r2");
    call.message_id = Some("a2".to_owned());
    write(&store, |tx| agent::upsert_tool_call(tx, &call)).unwrap();
    write(&store, |tx| {
        agent::insert_file_change(tx, &change("s", "fc2", "r2", FileChangeStatus::Pending))
    })
    .unwrap();

    let preview = agent::preview_message_deletion(&store, "s", "u2")
        .unwrap()
        .unwrap();
    assert_eq!(
        preview,
        MessageDeletion {
            messages: 2,
            runs: 1,
            tool_calls: 1,
            file_changes: 1,
            pending_file_changes: 1,
        }
    );
    assert_eq!(
        write(&store, |tx| agent::delete_message(tx, "s", "u2")).unwrap(),
        Some(preview)
    );
    assert_eq!(session_ids(&store, "s"), ["u1", "a1"]);
    assert!(agent::get_agent_run(&store, "r2").unwrap().is_none());
    assert!(agent::get_agent_run(&store, "r1").unwrap().is_some());
    assert!(
        agent::list_chat_file_changes(&store, "s")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        write(&store, |tx| agent::delete_message(tx, "s", "ghost")).unwrap(),
        None
    );
}
