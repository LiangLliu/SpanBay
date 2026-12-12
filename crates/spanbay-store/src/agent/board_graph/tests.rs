//! The run board: atomic replacement, cascades with the chat, cards, change patches, structure
//! rules and the startup transition.

use spanbay_model::agent::board::{BoardCardGroup, BoardOrigin};
use spanbay_model::agent::roles::NodeFunction;

use super::*;
use crate::agent::test_support::*;
use crate::{agent, write};

const CAPS: BoardCaps = BoardCaps {
    stages: 10,
    nodes: 50,
};

fn node(key: &str, deps: &[&str]) -> BoardTaskDraft {
    BoardTaskDraft {
        writes: Vec::new(),
        key: key.to_owned(),
        title: format!("Do {key}"),
        brief: String::new(),
        function: NodeFunction::Implementer,
        model_role: None,
        kind: None,
        depends_on: deps.iter().map(|&dep| dep.to_owned()).collect(),
    }
}

fn stage(title: &str, tasks: Vec<BoardTaskDraft>) -> BoardStageDraft {
    BoardStageDraft {
        title: title.to_owned(),
        tasks,
    }
}

fn draft(stages: Vec<BoardStageDraft>) -> BoardDraft {
    BoardDraft {
        title: "Fix it".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages,
    }
}

/// Stage `a` with `a1 -> a2`, stage `b` with `b1`.
fn two_stages() -> BoardDraft {
    draft(vec![
        stage("a", vec![node("a1", &[]), node("a2", &["a1"])]),
        stage("b", vec![node("b1", &[])]),
    ])
}

fn replace(store: &Connection, board: &BoardDraft) -> Result<Board, StorageError> {
    write(store, |tx| agent::replace_board(tx, "s", board, CAPS, 10))
}

fn task<'a>(board: &'a Board, key: &str) -> &'a BoardTask {
    board
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .find(|task| task.key == key)
        .unwrap()
}

fn set_status(store: &Connection, task_id: &str, status: BoardTaskStatus) {
    assert!(
        write(store, |tx| agent::set_board_task_status(
            tx, task_id, status, 20
        ))
        .unwrap()
    );
}

fn count(store: &Connection, table: &str) -> i64 {
    store
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn rejected(result: Result<Board, StorageError>, needle: &str) {
    match result {
        Err(StorageError::InvalidAgentData { reason }) => {
            assert!(reason.contains(needle), "{reason}");
        }
        other => panic!("expected a rejection containing {needle:?}, got {other:?}"),
    }
}

#[test]
fn a_replacement_swaps_the_whole_board_and_unlinks_old_runs() {
    let store = store_with(&["s"]);
    let old = replace(&store, &two_stages()).unwrap();
    let old_task = task(&old, "a1").id.clone();
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r1", "s", AgentRunStatus::Running, 1))
    })
    .unwrap();
    store
        .execute(
            "UPDATE agent_runs SET board_task_id = ?1 WHERE id = 'r1'",
            params![old_task],
        )
        .unwrap();

    let new = replace(&store, &draft(vec![stage("only", vec![node("x", &[])])])).unwrap();

    assert_ne!(new.id, old.id);
    assert_eq!(agent::load_board(&store, "s").unwrap(), Some(new));
    assert_eq!(count(&store, "agent_boards"), 1);
    assert_eq!(count(&store, "agent_board_stages"), 1);
    assert_eq!(count(&store, "agent_board_tasks"), 1);
    assert_eq!(count(&store, "agent_board_task_deps"), 0);
    let link: Option<String> = store
        .query_row(
            "SELECT board_task_id FROM agent_runs WHERE id = 'r1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(link, None);
}

#[test]
fn a_rejected_replacement_keeps_the_old_board() {
    let store = store_with(&["s"]);
    let old = replace(&store, &two_stages()).unwrap();
    rejected(
        replace(&store, &draft(vec![stage("a", vec![node("a1", &["a1"])])])),
        "itself",
    );
    assert_eq!(agent::load_board(&store, "s").unwrap(), Some(old));
}

#[test]
fn purging_the_chat_deletes_its_board() {
    let store = store_with(&["s"]);
    replace(&store, &two_stages()).unwrap();
    write(&store, |tx| agent::soft_delete_session(tx, "s", 5)).unwrap();
    write(&store, |tx| agent::purge_deleted_sessions(tx, 6)).unwrap();
    for table in [
        "agent_boards",
        "agent_board_stages",
        "agent_board_tasks",
        "agent_board_task_deps",
    ] {
        assert_eq!(count(&store, table), 0, "{table}");
    }
}

#[test]
fn a_soft_deleted_chat_hides_its_card_until_restored() {
    let store = store_with(&["s", "t"]);
    let board = replace(&store, &two_stages()).unwrap();
    set_status(&store, &task(&board, "a1").id, BoardTaskStatus::Done);

    let cards = agent::list_board_cards(&store, 3).unwrap();
    assert_eq!(cards.len(), 1, "a chat without a board has no card");
    let card = &cards[0];
    assert_eq!(card.session_id, "s");
    assert_eq!(card.group, BoardCardGroup::Running);
    assert_eq!((card.done, card.total, card.stage_count), (1, 3, 2));
    assert_eq!(card.current_stage_ord, Some(0));
    assert_eq!(card.current_stage_title.as_deref(), Some("a"));

    write(&store, |tx| agent::soft_delete_session(tx, "s", 30)).unwrap();
    assert!(agent::list_board_cards(&store, 3).unwrap().is_empty());
    write(&store, |tx| agent::restore_session(tx, "s")).unwrap();
    assert_eq!(agent::list_board_cards(&store, 3).unwrap().len(), 1);
}

#[test]
fn a_card_shows_its_stage_dots_folder_running_and_waiting_nodes() {
    let store = store_with(&["s"]);
    store
        .execute(
            "UPDATE agent_sessions SET workspace_dir = '/work/app' WHERE id = 's'",
            [],
        )
        .unwrap();
    let board = replace(&store, &two_stages()).unwrap();
    set_status(&store, &task(&board, "a1").id, BoardTaskStatus::Done);
    set_status(&store, &task(&board, "a2").id, BoardTaskStatus::Running);
    // The running node's run waits for an approval; an earlier, finished run of it does not count.
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r1", "s", AgentRunStatus::WaitingApproval, 1))?;
        agent::insert_agent_run(tx, &run("r0", "s", AgentRunStatus::Completed, 0))?;
        agent::set_run_board_task(tx, "r1", &task(&board, "a2").id)?;
        agent::set_run_board_task(tx, "r0", &task(&board, "a2").id)
    })
    .unwrap();

    let card = agent::list_board_cards(&store, 4).unwrap().remove(0);
    assert_eq!(
        card.stages,
        vec![
            vec![BoardTaskStatus::Done, BoardTaskStatus::Running],
            vec![BoardTaskStatus::Pending]
        ]
    );
    assert_eq!(card.workspace_dir.as_deref(), Some("/work/app"));
    assert_eq!((card.running, card.concurrency, card.waiting), (1, 4, 1));
}

#[test]
fn a_change_keeps_finished_nodes_and_rejects_editing_them() {
    let store = store_with(&["s"]);
    let board = replace(&store, &two_stages()).unwrap();
    let a1 = task(&board, "a1").id.clone();
    set_status(&store, &a1, BoardTaskStatus::Done);
    write(&store, |tx| {
        agent::record_board_task_output(tx, &a1, Some("found it"), Some("{\"n\":1}"), None, 21)
    })
    .unwrap();
    let before = agent::load_board(&store, "s").unwrap().unwrap();
    let patch = |stages: Vec<BoardStageDraft>, rework: &[&str]| BoardChangePatch {
        title: "Fix it".to_owned(),
        goal: String::new(),
        stages,
        rework: rework.iter().map(|&key| key.to_owned()).collect(),
    };
    let apply = |patch: &BoardChangePatch| {
        write(&store, |tx| {
            agent::apply_change_patch(tx, "s", patch, CAPS, 30)
        })
    };

    let mut edited = node("a1", &[]);
    edited.title = "Something else".to_owned();
    rejected(
        apply(&patch(
            vec![
                stage("a", vec![edited.clone(), node("a2", &["a1"])]),
                stage("b", vec![node("b1", &[])]),
            ],
            &[],
        )),
        "finished",
    );
    rejected(
        apply(&patch(
            vec![
                stage("a", vec![node("a2", &[])]),
                stage("b", vec![node("b1", &[])]),
            ],
            &[],
        )),
        "finished",
    );
    assert_eq!(agent::load_board(&store, "s").unwrap(), Some(before));

    // Unfinished nodes change freely and new ones join; the finished one keeps id and output.
    let after = apply(&patch(
        vec![
            stage(
                "a",
                vec![node("a1", &[]), node("a2", &["a1"]), node("a3", &["a1"])],
            ),
            stage("b", vec![node("b2", &[])]),
        ],
        &[],
    ))
    .unwrap();
    let kept = task(&after, "a1");
    assert_eq!(kept.id, a1);
    assert_eq!(kept.status, BoardTaskStatus::Done);
    assert_eq!(kept.output_summary.as_deref(), Some("found it"));
    assert_eq!(task(&after, "a3").status, BoardTaskStatus::Pending);
    assert!(after.stages[1].tasks.iter().all(|task| task.key == "b2"));

    // Reworking lets a finished node change and sends it back to pending.
    let reworked = apply(&patch(
        vec![
            stage("a", vec![edited, node("a2", &["a1"])]),
            stage("b", vec![node("b2", &[])]),
        ],
        &["a1"],
    ))
    .unwrap();
    let a1_after = task(&reworked, "a1");
    assert_eq!(a1_after.id, a1);
    assert_eq!(a1_after.status, BoardTaskStatus::Pending);
    assert_eq!(a1_after.title, "Something else");
    assert_eq!(a1_after.output_summary, None);
}

#[test]
fn a_failed_node_blocks_its_downstream_until_it_runs_again() {
    let store = store_with(&["s"]);
    let board = replace(&store, &two_stages()).unwrap();
    let a1 = task(&board, "a1").id.clone();
    set_status(&store, &a1, BoardTaskStatus::Failed);
    let board = agent::load_board(&store, "s").unwrap().unwrap();
    assert_eq!(task(&board, "a2").status, BoardTaskStatus::Blocked);
    assert_eq!(task(&board, "b1").status, BoardTaskStatus::Pending);

    set_status(&store, &a1, BoardTaskStatus::Running);
    let board = agent::load_board(&store, "s").unwrap().unwrap();
    assert_eq!(task(&board, "a2").status, BoardTaskStatus::Pending);
    assert_eq!(task(&board, "a1").attempt, 1);
}

#[test]
fn structure_rules_reject_cross_stage_deps_cycles_and_oversize_boards() {
    let store = store_with(&["s"]);
    rejected(
        replace(
            &store,
            &draft(vec![
                stage("a", vec![node("a1", &[])]),
                stage("b", vec![node("b1", &["a1"])]),
            ]),
        ),
        "another stage",
    );
    rejected(
        replace(
            &store,
            &draft(vec![stage(
                "a",
                vec![node("a1", &["a2"]), node("a2", &["a1"])],
            )]),
        ),
        "cycle",
    );
    rejected(
        replace(
            &store,
            &draft(vec![
                stage("a", vec![node("k", &[])]),
                stage("b", vec![node("k", &[])]),
            ]),
        ),
        "twice",
    );
    let many: Vec<BoardStageDraft> = (0..11)
        .map(|index| stage(&format!("s{index}"), vec![node(&format!("n{index}"), &[])]))
        .collect();
    rejected(replace(&store, &draft(many)), "stages");
    let wide: Vec<BoardTaskDraft> = (0..51)
        .map(|index| node(&format!("n{index}"), &[]))
        .collect();
    rejected(replace(&store, &draft(vec![stage("a", wide)])), "nodes");
    assert_eq!(agent::load_board(&store, "s").unwrap(), None);
}

#[test]
fn startup_interrupts_running_boards_and_returns_running_nodes_to_pending() {
    let store = store_with(&["s", "t"]);
    let board = replace(&store, &two_stages()).unwrap();
    let a1 = task(&board, "a1").id.clone();
    set_status(&store, &a1, BoardTaskStatus::Running);
    write(&store, |tx| {
        agent::replace_board(tx, "t", &two_stages(), CAPS, 10)?;
        agent::set_board_status(tx, "t", BoardStatus::Paused, 11)
    })
    .unwrap();

    assert_eq!(
        write(&store, |tx| agent::mark_interrupted_boards_on_startup(
            tx, 50
        ))
        .unwrap(),
        1
    );

    let board = agent::load_board(&store, "s").unwrap().unwrap();
    assert_eq!(board.status, BoardStatus::Interrupted);
    assert_eq!(task(&board, "a1").status, BoardTaskStatus::Pending);
    let paused = agent::load_board(&store, "t").unwrap().unwrap();
    assert_eq!(paused.status, BoardStatus::Paused);
    let cards = agent::list_board_cards(&store, 3).unwrap();
    assert!(
        cards
            .iter()
            .all(|card| card.group == BoardCardGroup::Paused)
    );
}

fn patch(stages: Vec<BoardStageDraft>) -> BoardChangePatch {
    BoardChangePatch {
        title: "Fix it".to_owned(),
        goal: String::new(),
        stages,
        rework: Vec::new(),
    }
}

fn apply(store: &Connection, patch: &BoardChangePatch) -> Result<Board, StorageError> {
    write(store, |tx| {
        agent::apply_change_patch(tx, "s", patch, CAPS, 30)
    })
}

#[test]
fn a_change_shrinks_stages_moves_unfinished_nodes_and_unlinks_dropped_runs() {
    let store = store_with(&["s"]);
    let board = replace(&store, &two_stages()).unwrap();
    // a2 runs; its run row is linked to it.
    let a2 = task(&board, "a2").id.clone();
    set_status(&store, &a2, BoardTaskStatus::Running);
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r1", "s", AgentRunStatus::Running, 1))?;
        agent::set_run_board_task(tx, "r1", &a2)
    })
    .unwrap();

    // b1 moves into stage a, a2 goes, stage b goes.
    let changed = apply(
        &store,
        &patch(vec![stage("a", vec![node("a1", &[]), node("b1", &[])])]),
    )
    .unwrap();
    assert_eq!(changed.stages.len(), 1);
    assert_eq!(count(&store, "agent_board_stages"), 1);
    let keys: Vec<&str> = changed.stages[0]
        .tasks
        .iter()
        .map(|t| t.key.as_str())
        .collect();
    assert_eq!(keys, ["a1", "b1"]);
    assert_eq!(task(&changed, "b1").id, task(&board, "b1").id);
    let link: Option<String> = store
        .query_row(
            "SELECT board_task_id FROM agent_runs WHERE id = 'r1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        link, None,
        "the dropped node's run keeps its row, not the link"
    );
}

#[test]
fn a_done_stage_takes_no_new_node_but_a_stopped_one_may_change() {
    let store = store_with(&["s"]);
    let board = replace(&store, &two_stages()).unwrap();
    for key in ["a1", "a2"] {
        set_status(&store, &task(&board, key).id, BoardTaskStatus::Done);
    }
    rejected(
        apply(
            &store,
            &patch(vec![
                stage(
                    "a",
                    vec![node("a1", &[]), node("a2", &["a1"]), node("a3", &[])],
                ),
                stage("b", vec![node("b1", &[])]),
            ]),
        ),
        "stage 'a' is done",
    );

    // A cancelled node (a stopped board) is not finished: it may change, and it is no progress.
    set_status(&store, &task(&board, "b1").id, BoardTaskStatus::Cancelled);
    let card = agent::list_board_cards(&store, 3).unwrap().remove(0);
    assert_eq!((card.done, card.total), (2, 3));
    assert_eq!(card.current_stage_ord, Some(1));
    let mut edited = node("b1", &[]);
    edited.title = "Do b1 better".to_owned();
    let changed = apply(
        &store,
        &patch(vec![
            stage("a", vec![node("a1", &[]), node("a2", &["a1"])]),
            stage("b", vec![edited]),
        ]),
    )
    .unwrap();
    assert_eq!(task(&changed, "b1").title, "Do b1 better");
}

#[test]
fn node_keys_with_edge_spaces_or_control_characters_are_refused() {
    let store = store_with(&["s"]);
    for key in ["a ", " a", "a\u{7}", &"k".repeat(65)] {
        rejected(
            replace(&store, &draft(vec![stage("a", vec![node(key, &[])])])),
            "node key",
        );
    }
    rejected(
        replace(
            &store,
            &draft(vec![stage("a", vec![node("a", &[]), node("b", &["a "])])]),
        ),
        "node key",
    );
}

#[test]
fn a_node_with_more_dependencies_than_the_board_holds_is_refused() {
    let store = store_with(&["s"]);
    let deps = ["a"; 51];
    rejected(
        replace(
            &store,
            &draft(vec![stage("only", vec![node("a", &[]), node("b", &deps)])]),
        ),
        "too many dependencies",
    );
}
