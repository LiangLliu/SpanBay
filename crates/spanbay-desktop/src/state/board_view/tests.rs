//! Board view-models: stage collapse defaults, Runs groups, in-stage layering, live-update dedupe.

use serde_json::{Value, json};

use super::*;

/// A node as the store returns it; `writes` is left to its serde default unless given.
fn task(id: &str, stage: &str, status: &str, deps: &[&str]) -> Value {
    json!({
        "id": id, "stage_id": stage, "key": id, "title": format!("Do {id}"), "brief": "",
        "function": "implementer", "model_role": null, "kind": null, "status": status,
        "attempt": 0, "progress": 0, "output_summary": null, "output_json": null, "error": null,
        "guidance": null, "started_at_ms": null, "finished_at_ms": null, "ord": 0,
        "depends_on": deps,
    })
}

fn stage(id: &str, ord: u32, status: &str, tasks: Vec<Value>) -> Value {
    json!({
        "id": id, "ord": ord, "title": id, "status": status, "started_at_ms": null,
        "finished_at_ms": null, "tasks": tasks,
    })
}

fn board(id: &str, updated_at_ms: i64, stages: Vec<Value>) -> Board {
    serde_json::from_value(json!({
        "session_id": "s", "id": id, "title": "Fix", "goal": "", "origin": "auto",
        "status": "running", "created_at_ms": 1, "updated_at_ms": updated_at_ms, "stages": stages,
    }))
    .unwrap()
}

/// Stage `done` finished, stage `run` running with a diamond `a -> (b, c) -> d`, stage `next`
/// not started.
fn sample(id: &str, updated_at_ms: i64) -> Board {
    board(
        id,
        updated_at_ms,
        vec![
            stage("done", 0, "done", vec![task("x", "done", "done", &[])]),
            stage(
                "run",
                1,
                "running",
                vec![
                    task("a", "run", "done", &[]),
                    task("b", "run", "running", &["a"]),
                    task("c", "run", "pending", &["a"]),
                    task("d", "run", "pending", &["b", "c"]),
                ],
            ),
            stage(
                "next",
                2,
                "pending",
                vec![task("n", "next", "pending", &[])],
            ),
        ],
    )
}

fn opened(board: Board) -> BoardViewState {
    let mut state = BoardViewState::default();
    assert!(state.open("s", |_| Some(board)));
    state
}

fn card(session: &str, status: &str, updated_at_ms: i64) -> BoardSessionCard {
    let status: spanbay_core::model::agent::board::BoardStatus =
        serde_json::from_value(json!(status)).unwrap();
    BoardSessionCard {
        session_id: session.to_owned(),
        session_title: session.to_owned(),
        board_id: format!("b-{session}"),
        board_title: "Fix".to_owned(),
        status,
        group: status.card_group(),
        done: 0,
        total: 1,
        stage_count: 1,
        current_stage_ord: Some(0),
        current_stage_title: Some("a".to_owned()),
        updated_at_ms,
        stages: Vec::new(),
        workspace_dir: None,
        running: 0,
        concurrency: 3,
        waiting: 0,
    }
}

#[test]
fn done_stages_collapse_running_ones_open_and_untouched_ones_stay_compact() {
    let mut state = opened(sample("b1", 10));
    let displays = |state: &BoardViewState| -> Vec<StageDisplay> {
        state
            .modal_view(0)
            .unwrap()
            .stages
            .iter()
            .map(|s| s.display)
            .collect()
    };
    assert_eq!(
        displays(&state),
        [
            StageDisplay::Collapsed,
            StageDisplay::Open,
            StageDisplay::Compact
        ]
    );
    assert_eq!(
        state.open_board().unwrap().selected_task_id.as_deref(),
        Some("b"),
        "the inspector starts on the running node"
    );

    state.toggle_stage("done");
    state.toggle_stage("run");
    assert_eq!(
        displays(&state),
        [
            StageDisplay::Open,
            StageDisplay::Collapsed,
            StageDisplay::Compact
        ]
    );
}

#[test]
fn cards_fall_into_four_groups_newest_first() {
    let mut state = BoardViewState::default();
    state.set_cards(vec![
        card("old", "running", 1),
        card("err", "error", 5),
        card("new", "running", 9),
        card("int", "interrupted", 3),
    ]);
    let groups = state.card_groups();
    let ids: Vec<Vec<&str>> = groups
        .iter()
        .map(|g| g.cards.iter().map(|c| c.session_id.as_str()).collect())
        .collect();
    assert_eq!(ids, [vec!["new", "old"], vec!["err"], vec!["int"], vec![]]);
    assert!(groups[3].is_empty());
    assert_eq!(state.card_count(), 4);
}

#[test]
fn a_stage_lays_out_by_dependency_depth_with_a_join() {
    let state = opened(sample("b1", 10));
    let view = state.modal_view(0).unwrap();
    let columns: Vec<Vec<&str>> = view.stages[1]
        .columns
        .iter()
        .map(|column| column.iter().map(|card| card.task.key.as_str()).collect())
        .collect();
    assert_eq!(columns, [vec!["a"], vec!["b", "c"], vec!["d"]]);
    let d = &view.stages[1].columns[2][0];
    assert!(d.is_join);
    assert_eq!(d.upstream, ["Do b", "Do c"]);
    assert!(!view.stages[1].columns[1][0].is_join);
    assert_eq!((view.done, view.total, view.running), (2, 6, 1));
}

#[test]
fn a_pending_node_names_the_running_node_holding_its_file() {
    let mut b = task("b", "run", "running", &[]);
    b["writes"] = json!(["src/lib.rs"]);
    let mut c = task("c", "run", "pending", &[]);
    c["writes"] = json!(["README.md", "src/lib.rs"]);
    let state = opened(board("b1", 1, vec![stage("run", 0, "running", vec![b, c])]));
    let view = state.modal_view(0).unwrap();
    let wait = view.stages[0].columns[0][1].write_wait.unwrap();
    assert_eq!((wait.node_title, wait.path), ("Do b", "src/lib.rs"));
    assert_eq!(view.stages[0].columns[0][0].write_wait, None);
}

#[test]
fn an_older_snapshot_of_another_board_is_dropped() {
    let mut state = opened(sample("new", 20));
    assert!(!state.apply_snapshot(sample("old", 10)));
    assert_eq!(state.open_board().unwrap().board.id, "new");
    assert!(
        !state.apply_snapshot(sample("new", 19)),
        "an older read of the same board"
    );
    assert!(state.apply_snapshot(sample("new", 20)));
}

#[test]
fn a_newer_board_id_replaces_the_open_board_and_resets_its_view() {
    let mut state = opened(sample("b1", 10));
    state.toggle_stage("done");
    state.select_task(Some("x"));

    let replacement = board(
        "b2",
        11,
        vec![stage(
            "only",
            0,
            "pending",
            vec![task("y", "only", "pending", &[])],
        )],
    );
    assert!(state.apply_snapshot(replacement));
    let open = state.open_board().unwrap();
    assert_eq!(open.board.id, "b2");
    assert_eq!(open.selected_task_id, None);
    assert_eq!(
        state.modal_view(0).unwrap().stages[0].display,
        StageDisplay::Compact
    );
}
