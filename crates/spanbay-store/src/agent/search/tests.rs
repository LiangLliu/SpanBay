//! Cross-session message search (trigram index and short-query scan), the in-chat find and how
//! tool results reach the index.

use crate::agent::test_support::*;
use crate::{agent, write};

fn found(store: &Connection, query: &str) -> Vec<String> {
    agent::search_agent_messages(store, query, 50)
        .unwrap()
        .into_iter()
        .map(|hit| hit.message_id)
        .collect()
}

#[test]
fn trigram_and_short_query_search_across_sessions_and_tools() {
    let store = store_with(&["a", "b"]);
    let mut sub = session("sub", 1);
    sub.parent_session_id = Some("a".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &sub)).unwrap();

    write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &message("a", "m1", "Please roll back the Kubernetes deployment", 10),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &assistant("b", "m2", "kubernetes is a scheduler with 50% off_sale", 20),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &message("a", "m3", r#"he said "hello" * -dash AND OR NOT"#, 30),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("sub", "ms", "kubernetes in subagent", 40))
    })
    .unwrap();

    assert_eq!(found(&store, "KUBERN"), ["m2", "m1"]);
    assert_eq!(found(&store, "ku"), ["m2", "m1"]);
    assert_eq!(found(&store, "%"), ["m2"]);
    assert_eq!(found(&store, "_"), ["m2"]);
    assert_eq!(found(&store, r#""hello""#), ["m3"]);
    assert_eq!(found(&store, "AND OR NOT"), ["m3"]);
    assert!(found(&store, "   ").is_empty());

    // Soft-deleted sessions hide from search and return on restore
    write(&store, |tx| agent::soft_delete_session(tx, "a", 9)).unwrap();
    assert_eq!(found(&store, "kubernetes"), ["m2"]);
    write(&store, |tx| agent::restore_session(tx, "a")).unwrap();
    assert_eq!(found(&store, "kubernetes"), ["m2", "m1"]);

    // Tool results are flagged
    let mut with_call = assistant_calling("a", "as1", &[("c1", "web_search")], 50);
    with_call.parts.push(HubPart::text("calling tool"));
    write(&store, |tx| {
        agent::append_assistant_with_pending_results(tx, &with_call, &tool_shell("a", "t1", 51))
    })
    .unwrap();
    write(&store, |tx| {
        agent::update_tool_result_part(tx, "t1", "c1", &result("c1", "RESULTBODY of search", false))
    })
    .unwrap();
    let hits = agent::search_agent_messages(&store, "RESULTBODY", 10).unwrap();
    assert_eq!(
        (hits[0].message_id.as_str(), hits[0].in_tool_output),
        ("t1", true)
    );
}

#[test]
fn fts_tracks_updates_and_deletes_and_bounds_cross_session_results() {
    let store = store_with(&["a"]);
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("a", "m1", "original wording", 1))
    })
    .unwrap();
    assert_eq!(found(&store, "original"), ["m1"]);
    store
        .execute(
            "UPDATE agent_messages SET search_text = 'replacement wording' WHERE id = 'm1'",
            [],
        )
        .unwrap();
    assert!(found(&store, "original").is_empty());
    assert_eq!(found(&store, "replacement"), ["m1"]);
    store
        .execute("DELETE FROM agent_messages WHERE id = 'm1'", [])
        .unwrap();
    assert!(found(&store, "replacement").is_empty());
    for i in 0..25 {
        let chat = format!("p{i}");
        write(&store, |tx| {
            agent::save_agent_session(tx, &session(&chat, 1))
        })
        .unwrap();
        write(&store, |tx| {
            agent::append_agent_message(
                tx,
                &message(&chat, &format!("limit{i}"), "limit probe", 10 + i),
            )
        })
        .unwrap();
    }
    let hits = |limit| {
        agent::search_agent_messages(&store, "limit probe", limit)
            .unwrap()
            .len()
    };
    assert_eq!((hits(3), hits(0), hits(u32::MAX)), (3, 1, 20));
}

#[test]
fn a_tool_result_is_indexed_by_its_head_and_tail_only() {
    let store = store_with(&["s"]);
    turns_of(&store, "s", 30);

    let big = format!("HEADWORD {} TAILWORD", "m".repeat(20_000));
    let with_middle = format!("{}MIDDLEWORD{}", &big[..10_000], &big[10_000..]);
    write(&store, |tx| {
        agent::append_assistant_with_pending_results(
            tx,
            &assistant_calling("s", "ac-1", &[("c1", "shell")], 400),
            &tool_shell("s", "tm-1", 401),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::update_tool_result_part(tx, "tm-1", "c1", &result("c1", &with_middle, false))
    })
    .unwrap();
    assert_eq!(
        agent::search_agent_messages(&store, "headword", 5)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        agent::search_agent_messages(&store, "tailword", 5)
            .unwrap()
            .len(),
        1
    );
    assert!(
        agent::search_agent_messages(&store, "middleword", 5)
            .unwrap()
            .is_empty()
    );
}
