//! The per-session queue: the cap, edit, remove, pop, put back at the front and clear.

use crate::agent::test_support::*;
use crate::{agent, write};
use spanbay_model::agent::{MAX_QUEUED_TURNS, QueuedContent};

#[test]
fn queue_caps_at_max_queued_turns_and_supports_edit_remove_pop_and_clear() {
    let store = store_with(&["a", "b"]);
    let parts = |t: &str| vec![HubPart::text(t)];
    let texts = |store: &Connection| -> Vec<String> {
        agent::list_queue(store, "a")
            .unwrap()
            .into_iter()
            .map(|turn| match &turn.parts[0] {
                HubPart::Text { text, .. } => text.clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    };

    let mut q_ids = Vec::new();
    for i in 0..MAX_QUEUED_TURNS {
        let turn = write(&store, |tx| {
            agent::add_queued_turn(tx, "a", &parts(&format!("m{i}")).into())
        })
        .unwrap()
        .unwrap();
        q_ids.push(turn.id);
    }
    assert_eq!(
        write(&store, |tx| agent::add_queued_turn(
            tx,
            "a",
            &parts("six").into()
        ))
        .unwrap(),
        None
    );
    assert!(
        write(&store, |tx| agent::add_queued_turn(
            tx,
            "ghost",
            &parts("x").into()
        ))
        .is_err()
    );

    assert!(
        write(&store, |tx| agent::update_queued_turn(
            tx,
            "a",
            &q_ids[1],
            &parts("m1_ed").into()
        ))
        .unwrap()
    );
    assert!(
        !write(&store, |tx| agent::update_queued_turn(
            tx,
            "b",
            &q_ids[1],
            &parts("x").into()
        ))
        .unwrap()
    );
    assert!(write(&store, |tx| agent::remove_queued_turn(tx, "a", &q_ids[4])).unwrap());
    assert_eq!(texts(&store), ["m0", "m1_ed", "m2", "m3"]);

    let front = write(&store, |tx| agent::pop_queue_front(tx, "a"))
        .unwrap()
        .unwrap();
    assert_eq!(front.id, q_ids[0]);
    // A turn put back goes first even into a full queue.
    write(&store, |tx| {
        agent::add_queued_turn(tx, "a", &parts("m5").into())
    })
    .unwrap();
    write(&store, |tx| {
        agent::add_queued_turn(tx, "a", &parts("m6").into())
    })
    .unwrap();
    assert_eq!(
        write(&store, |tx| agent::add_queued_turn(
            tx,
            "a",
            &parts("m7").into()
        ))
        .unwrap(),
        None
    );
    write(&store, |tx| {
        agent::requeue_front(tx, "a", &front.parts.into())
    })
    .unwrap();
    assert_eq!(texts(&store), ["m0", "m1_ed", "m2", "m3", "m5", "m6"]);
    assert_eq!(agent::sessions_with_queue(&store).unwrap(), ["a"]);
    assert_eq!(write(&store, |tx| agent::clear_queue(tx, "a")).unwrap(), 6);
    assert_eq!(
        write(&store, |tx| agent::pop_queue_front(tx, "a")).unwrap(),
        None
    );
    assert!(agent::sessions_with_queue(&store).unwrap().is_empty());
}

#[test]
fn queued_content_round_trips_skills_contexts_and_board_mode() {
    let store = store_with(&["a"]);
    let content = QueuedContent {
        parts: vec![HubPart::text("new")],
        skills: vec!["review".to_owned()],
        contexts: vec![
            serde_json::json!({"kind": "request", "workspace_id": "w", "request_id": "r"}),
        ],
        board_mode: spanbay_model::agent::board::BoardMode::Build,
    };
    write(&store, |tx| agent::add_queued_turn(tx, "a", &content))
        .unwrap()
        .unwrap();
    let queue = agent::list_queue(&store, "a").unwrap();
    assert_eq!(
        (
            queue[0].parts.clone(),
            queue[0].skills.clone(),
            queue[0].contexts.clone(),
            queue[0].board_mode
        ),
        (
            content.parts,
            content.skills,
            content.contexts,
            content.board_mode
        )
    );
}

#[test]
fn taking_a_queued_turn_closes_the_gap_and_an_unknown_id_changes_nothing() {
    let store = store_with(&["a"]);
    let ids: Vec<String> = ["m0", "m1", "m2"]
        .iter()
        .map(|text| {
            write(&store, |tx| {
                agent::add_queued_turn(tx, "a", &vec![HubPart::text(*text)].into())
            })
            .unwrap()
            .unwrap()
            .id
        })
        .collect();
    let ords = |store: &Connection| -> Vec<(String, u32)> {
        agent::list_queue(store, "a")
            .unwrap()
            .into_iter()
            .map(|turn| (turn.id, turn.ord))
            .collect()
    };

    let taken = write(&store, |tx| agent::take_queued_turn(tx, "a", &ids[1]))
        .unwrap()
        .unwrap();
    assert_eq!(taken.parts, [HubPart::text("m1")]);
    assert_eq!(ords(&store), [(ids[0].clone(), 0), (ids[2].clone(), 1)]);
    assert_eq!(
        write(&store, |tx| agent::take_queued_turn(tx, "a", "ghost")).unwrap(),
        None
    );
    assert_eq!(
        write(&store, |tx| agent::take_queued_turn(tx, "b", &ids[0])).unwrap(),
        None
    );
    assert_eq!(ords(&store), [(ids[0].clone(), 0), (ids[2].clone(), 1)]);
}
