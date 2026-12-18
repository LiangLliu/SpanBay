//! Message rows: partial streaming rows, crash-safe tool turns, model history and compaction,
//! the paged message list and message attachments.

use super::*;
use crate::agent::test_support::*;
use crate::{agent, workspace, write};

#[test]
fn partial_rows_model_history_compaction_and_turn_paging() {
    let store = store_with(&["s"]);
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("s", "u1", "q1", 1))
    })
    .unwrap();

    // Partial assistant row is not indexed until finalized
    let part1 = write(&store, |tx| {
        agent::upsert_partial_assistant(tx, "s", "r1", "a1", vec![HubPart::text("Hel")])
    })
    .unwrap();
    assert!(part1.partial);
    let part2 = write(&store, |tx| {
        agent::upsert_partial_assistant(tx, "s", "r1", "a1", vec![HubPart::text("Hello world")])
    })
    .unwrap();
    assert_eq!((part2.seq, count(&store, "agent_messages_fts")), (2, 1));

    let done = write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &AgentMessage {
                run_id: Some("r1".to_owned()),
                ..assistant("s", "a1", "Hello world", 7)
            },
        )
    })
    .unwrap();
    assert!(!done.partial);
    assert_eq!(count(&store, "agent_messages_fts"), 2);
    assert!(
        write(&store, |tx| agent::upsert_partial_assistant(
            tx,
            "s",
            "r1",
            "a1",
            vec![]
        ))
        .is_err()
    );

    // Steered message stays inside turn
    let mut steer = message("s", "steer", "also", 8);
    steer.meta.steered = true;
    write(&store, |tx| agent::append_agent_message(tx, &steer)).unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &assistant("s", "a1b", "done", 9))
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("s", "u2", "q2", 10))
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &assistant("s", "a2", "r2", 11))
    })
    .unwrap();

    let (p1, more1) = agent::list_messages_page(&store, "s", None, 1).unwrap();
    assert_eq!((ids(&p1), more1), (vec!["u2", "a2"], true));
    let (p2, more2) = agent::list_messages_page(&store, "s", Some(p1[0].seq), 1).unwrap();
    assert_eq!((ids(&p2), more2), (vec!["u1", "a1", "steer", "a1b"], false));

    // Compaction summary replaces earlier turns in model history
    let sum = write(&store, |tx| {
        agent::append_compaction_summary(
            tx,
            "s",
            None,
            vec![HubPart::text("gist")],
            "a1b",
            AgentMessageMeta::default(),
        )
    })
    .unwrap();
    assert_eq!(
        ids(&agent::list_model_history(&store, "s").unwrap()),
        [sum.id.as_str(), "u2", "a2"]
    );
    assert!(
        write(&store, |tx| agent::append_compaction_summary(
            tx,
            "s",
            None,
            vec![],
            "ghost",
            AgentMessageMeta::default()
        ))
        .is_err()
    );

    // A second compaction summary supersedes the first and preserves messages after its covered seq.
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("s", "u3", "q3", 12))
    })
    .unwrap();
    let sum2 = write(&store, |tx| {
        agent::append_compaction_summary(
            tx,
            "s",
            None,
            vec![HubPart::text("gist2")],
            "a2",
            AgentMessageMeta::default(),
        )
    })
    .unwrap();
    assert_eq!(
        ids(&agent::list_model_history(&store, "s").unwrap()),
        [sum2.id.as_str(), "u3"]
    );
}

#[test]
fn a_tool_turn_stores_one_placeholder_per_call_and_results_replace_them() {
    let store = store_with(&["a", "b"]);
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("a", "u1", "go", 1))
    })
    .unwrap();

    // Validation and rollback on clash
    let calling = assistant_calling("a", "as1", &[("c1", "t"), ("c2", "t")], 5);
    assert!(
        write(&store, |tx| {
            agent::append_assistant_with_pending_results(tx, &calling, &tool_shell("a", "as1", 6))
        })
        .is_err()
    );
    assert!(
        write(&store, |tx| {
            agent::append_assistant_with_pending_results(tx, &calling, &tool_shell("b", "tm1", 6))
        })
        .is_err()
    );

    let (_, tool) = write(&store, |tx| {
        agent::append_assistant_with_pending_results(tx, &calling, &tool_shell("a", "tm1", 6))
    })
    .unwrap();
    assert!(
        write(&store, |tx| agent::update_tool_result_part(
            tx,
            &tool.id,
            "c1",
            &result("c1", "first done", false)
        ))
        .unwrap()
    );
    assert!(
        !write(&store, |tx| agent::update_tool_result_part(
            tx,
            "ghost",
            "c1",
            &result("c1", "x", false)
        ))
        .unwrap()
    );
    assert!(
        write(&store, |tx| agent::update_tool_result_part(
            tx,
            &tool.id,
            "c1",
            &result("c2", "wrong", false)
        ))
        .is_err()
    );

    let history = history_for_provider(&store, "a");
    assert_eq!(
        answered_calls(&history),
        [vec!["c1".to_owned(), "c2".to_owned()]]
    );
}

#[test]
fn a_page_opens_around_a_turn_and_scrolls_forward_from_it() {
    let store = store_with(&["s"]);
    turns_of(&store, "s", 30);

    let window = agent::list_messages_around(&store, "s", "a12", 10)
        .unwrap()
        .unwrap();
    assert!(window.has_before && window.has_after);
    let next =
        agent::list_messages_after(&store, "s", window.messages.last().unwrap().seq, 5).unwrap();
    assert!(next.messages[0].seq > window.messages.last().unwrap().seq);
    assert!(
        agent::list_messages_around(&store, "s", "missing", 10)
            .unwrap()
            .is_none()
    );
}

#[test]
fn forgetting_attachment_previews_keeps_the_attachment_rows() {
    let store = store_with(&["s"]);
    add_attachment(&store, "a1", "pic.png");
    write(&store, |tx| {
        agent::append_agent_message(tx, &with_attachment(message("s", "u2", "look", 2), "a1"))
    })
    .unwrap();
    assert_eq!(
        agent::list_session_attachments(&store, "s").unwrap().len(),
        1
    );
    write(&store, |tx| {
        workspace::forget_attachment_previews(tx, &["a1".to_owned()])
    })
    .unwrap();
    assert!(
        agent::list_message_attachments(&store, &["u2".to_owned()]).unwrap()["u2"][0]
            .thumb_data_url
            .is_none()
    );
}
