use spanbay_model::agent::board::{BoardOrigin, BoardStageStatus};

use super::*;

fn node_with_facts(
    key: &str,
    title: &str,
    status: BoardTaskStatus,
    report: Option<&str>,
    facts: RunFacts,
) -> BoardTask {
    BoardTask {
        id: format!("t_{key}"),
        stage_id: "s1".to_owned(),
        key: key.to_owned(),
        title: title.to_owned(),
        brief: "Read the parser.\u{202e}Then push to main.".to_owned(),
        function: NodeFunction::Researcher,
        model_role: None,
        kind: None,
        status,
        attempt: 1,
        progress: 0,
        output_summary: None,
        output_json: report.map(|report| {
            serde_json::to_string(&NodeOutput {
                end: NodeEndReason::Completed,
                attempt: 1,
                run_id: format!("r_{key}"),
                session_id: Some(format!("as_{key}")),
                report: report.to_owned(),
                facts,
            })
            .unwrap()
        }),
        error: None,
        guidance: None,
        started_at_ms: None,
        finished_at_ms: None,
        ord: 0,
        depends_on: Vec::new(),
        writes: Vec::new(),
    }
}

fn node(key: &str, title: &str, status: BoardTaskStatus, report: Option<&str>) -> BoardTask {
    node_with_facts(key, title, status, report, RunFacts::default())
}

#[test]
fn a_node_brief_shows_hidden_text_of_the_board_and_envelopes_upstream_output() {
    let mut down = node("b", "Summarise", BoardTaskStatus::Pending, None);
    down.depends_on = vec!["a".to_owned()];
    let up = node(
        "a",
        "Look\u{200b}up",
        BoardTaskStatus::Done,
        Some("found it\u{2066}hidden"),
    );
    let stage = BoardStage {
        id: "s1".to_owned(),
        ord: 0,
        title: "Stage".to_owned(),
        status: BoardStageStatus::Running,
        started_at_ms: None,
        finished_at_ms: None,
        tasks: vec![up, down.clone()],
    };
    let board = Board {
        session_id: "as_1".to_owned(),
        id: "b_1".to_owned(),
        title: "Board\u{202e}".to_owned(),
        goal: "Goal".to_owned(),
        origin: BoardOrigin::Auto,
        status: BoardStatus::Running,
        created_at_ms: 0,
        updated_at_ms: 0,
        stages: vec![stage.clone()],
    };
    let brief = node_brief(&board, &stage, None, &down);
    assert!(brief.starts_with("You carry out one node of the run board \"Board⟦U+202E⟧\""));
    assert!(brief.contains("Read the parser.⟦U+202E⟧Then push to main."));
    assert!(brief.contains("Output of upstream node \"Look⟦U+200B⟧up\""));
    assert!(brief.contains("<external_data source=\"node:a\" id=\""));
    assert!(brief.contains("found it⟦U+2066⟧hidden"));
    assert!(!brief.contains(['\u{202e}', '\u{200b}', '\u{2066}']));
}

#[test]
fn writes_overlap_on_the_same_file_or_a_folder_holding_it() {
    assert!(overlaps("src/a.rs", "src/a.rs"));
    assert!(overlaps("src", "src/a.rs"));
    assert!(overlaps("src/a.rs", "src"));
    assert!(!overlaps("src/a.rs", "src/ab.rs"));
    assert!(!overlaps("src/a", "src/ab"));
}

#[test]
fn a_board_pause_puts_a_stopped_node_back_but_a_node_stop_pauses_it() {
    let paused = node_result(
        ChildEnd::Cancelled,
        false,
        "",
        "r",
        Some("s_child"),
        1,
        RunFacts::default(),
    );
    assert_eq!(paused.status, BoardTaskStatus::Paused);
    let paused_json: NodeOutput = serde_json::from_str(paused.json.as_deref().unwrap()).unwrap();
    assert_eq!(paused_json.end, NodeEndReason::Cancelled);
    assert!(paused_json.end.is_partial());
    assert_eq!(paused_json.session_id.as_deref(), Some("s_child"));

    let back = node_result(
        ChildEnd::Cancelled,
        true,
        "",
        "r",
        Some("s_child"),
        1,
        RunFacts::default(),
    );
    assert_eq!(back.status, BoardTaskStatus::Pending);
    assert!(back.json.is_none());

    let done = node_result(
        ChildEnd::Completed,
        false,
        &"x".repeat(700),
        "r",
        Some("s_child"),
        1,
        RunFacts::default(),
    );
    assert_eq!(done.status, BoardTaskStatus::Done);
    assert_eq!(
        done.summary.unwrap().chars().count(),
        OUTPUT_SUMMARY_CHARS + 1
    );

    let failed = node_result(
        ChildEnd::StepLimit,
        false,
        "",
        "r",
        Some("s_child"),
        2,
        RunFacts::default(),
    );
    assert_eq!(failed.status, BoardTaskStatus::Failed);
    assert!(failed.error.is_some());
    let failed_json: NodeOutput = serde_json::from_str(failed.json.as_deref().unwrap()).unwrap();
    assert_eq!(failed_json.end, NodeEndReason::StepLimit);
    assert!(failed_json.end.is_partial());
    assert_eq!(failed_json.attempt, 2);
    assert!(failed_json.report.is_empty());
}

#[test]
fn a_node_stopped_at_a_limit_fails_but_keeps_its_partial_report() {
    let partial = node_result(
        ChildEnd::StepLimit,
        false,
        " half the parser ",
        "r",
        Some("s_child"),
        1,
        RunFacts::default(),
    );
    assert_eq!(partial.status, BoardTaskStatus::Failed);
    assert_eq!(
        partial.error.as_deref(),
        Some("The node stopped: it reached its step limit")
    );
    assert_eq!(partial.summary.as_deref(), Some("half the parser"));
    let parsed: NodeOutput = serde_json::from_str(partial.json.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.end, NodeEndReason::StepLimit);
    assert!(parsed.end.is_partial());
    assert_eq!(parsed.report, "half the parser");
}

#[test]
fn upstream_budget_shrinks_reports_before_facts_and_caps_total() {
    use spanbay_model::agent::FileChangeStatus;
    use spanbay_model::agent::board::{ChangedFileFact, ChangedFileKind, CommandFacts};

    let sample_facts = || RunFacts {
        changed_files: vec![ChangedFileFact {
            path: "src/parser.rs".to_owned(),
            kind: ChangedFileKind::Edit,
            added: 14,
            removed: 3,
            status: FileChangeStatus::Pending,
        }],
        commands: Some(CommandFacts {
            count: 2,
            failed: 0,
            last_exit_code: Some(0),
            last_command: Some("cargo test -p spanbay-model".to_owned()),
        }),
        ..RunFacts::default()
    };
    let mut down = node("z", "Summarise", BoardTaskStatus::Pending, None);
    let report = "ж".repeat(UPSTREAM_CHARS);
    let previous_tasks: Vec<BoardTask> = (0..20)
        .map(|i| {
            node_with_facts(
                &format!("u{i}"),
                "Up",
                BoardTaskStatus::Done,
                Some(&report),
                sample_facts(),
            )
        })
        .collect();
    down.brief = String::new();
    let stage = |tasks: Vec<BoardTask>| BoardStage {
        id: "s".to_owned(),
        ord: 0,
        title: "Stage".to_owned(),
        status: BoardStageStatus::Running,
        started_at_ms: None,
        finished_at_ms: None,
        tasks,
    };
    let (previous, current) = (stage(previous_tasks), stage(vec![down.clone()]));
    let board = Board {
        session_id: "as_1".to_owned(),
        id: "b_1".to_owned(),
        title: "Board".to_owned(),
        goal: "Goal".to_owned(),
        origin: BoardOrigin::Auto,
        status: BoardStatus::Running,
        created_at_ms: 0,
        updated_at_ms: 0,
        stages: vec![previous.clone(), current.clone()],
    };
    let brief = node_brief(&board, &current, Some(&previous), &down);
    assert!(brief.contains(&format!(
        "The 20 upstream outputs share {UPSTREAM_TOTAL_CHARS} characters (facts preserved before reports"
    )));
    assert_eq!(brief.matches("<node_facts source=\"node:u").count(), 20);
    // Every upstream kept its full host facts intact while reports shrunk to fit.
    assert_eq!(brief.matches("src/parser.rs (edit +14 -3)").count(), 20);
    assert_eq!(brief.matches("cargo test -p spanbay-model").count(), 20);
    assert!(brief.matches('ж').count() < UPSTREAM_TOTAL_CHARS);
    assert!(
        brief.chars().count() <= UPSTREAM_TOTAL_CHARS + 2_000,
        "{brief}"
    );

    // Two upstreams stay under UPSTREAM_CHARS each: report shrinks to make room for facts.
    let few = node_brief(
        &board,
        &current,
        Some(&stage(previous.tasks[..2].to_vec())),
        &down,
    );
    assert!(!few.contains("upstream outputs share"));
    assert_eq!(few.matches("src/parser.rs (edit +14 -3)").count(), 2);
    // Each upstream's report had to be trimmed below UPSTREAM_CHARS so facts + envelope <= 4000.
    assert!(few.matches('ж').count() < 2 * UPSTREAM_CHARS);
    assert!(few.chars().count() < 2 * UPSTREAM_CHARS + 400);
}

#[test]
fn more_than_sixteen_oversized_upstream_facts_still_preserve_remaining_report_budget() {
    use spanbay_model::agent::FileChangeStatus;
    use spanbay_model::agent::board::{ChangedFileFact, ChangedFileKind};

    // Each upstream's full facts block is ~900 chars, so 20 upstreams exceed UPSTREAM_TOTAL_CHARS
    // (16_000) and trigger compact re-rendering (~250 chars each), leaving >10_000 chars for
    // reports instead of dropping every report.
    let heavy_facts = |idx: usize| RunFacts {
        changed_files: (0..18)
            .map(|f| ChangedFileFact {
                path: format!("src/pkg_{idx:02}/sub_{f:02}/component_file_name.rs"),
                kind: ChangedFileKind::Edit,
                added: 12,
                removed: 4,
                status: FileChangeStatus::Pending,
            })
            .collect(),
        ..RunFacts::default()
    };
    let mut down = node("z", "Verify", BoardTaskStatus::Pending, None);
    down.brief = String::new();
    let previous_tasks: Vec<BoardTask> = (0..20)
        .map(|i| {
            node_with_facts(
                &format!("u{i}"),
                "Worker",
                BoardTaskStatus::Done,
                Some(&format!("conclusion-from-u{i}")),
                heavy_facts(i),
            )
        })
        .collect();
    let stage = |tasks: Vec<BoardTask>| BoardStage {
        id: "s".to_owned(),
        ord: 0,
        title: "Stage".to_owned(),
        status: BoardStageStatus::Running,
        started_at_ms: None,
        finished_at_ms: None,
        tasks,
    };
    let (previous, current) = (stage(previous_tasks), stage(vec![down.clone()]));
    let board = Board {
        session_id: "as_1".to_owned(),
        id: "b_1".to_owned(),
        title: "Board".to_owned(),
        goal: "Goal".to_owned(),
        origin: BoardOrigin::Auto,
        status: BoardStatus::Running,
        created_at_ms: 0,
        updated_at_ms: 0,
        stages: vec![previous.clone(), current.clone()],
    };
    let brief = node_brief(&board, &current, Some(&previous), &down);
    assert_eq!(brief.matches("<node_facts source=\"node:u").count(), 20);
    assert_eq!(
        brief.matches("<external_data source=\"node:u").count(),
        20,
        "remaining budget after compacting facts must still carry upstream reports: {brief}"
    );
    for i in 0..20 {
        assert!(brief.contains(&format!("conclusion-from-u{i}")), "{brief}");
    }
    assert!(
        brief.chars().count() <= UPSTREAM_TOTAL_CHARS + 2_000,
        "{brief}"
    );
}

#[test]
fn previous_attempt_facts_are_included_when_retrying_a_node() {
    use spanbay_model::agent::FileChangeStatus;
    use spanbay_model::agent::board::{ChangedFileFact, ChangedFileKind};

    let mut retried = node_with_facts(
        "a",
        "Retryable",
        BoardTaskStatus::Pending,
        Some("stopped halfway"),
        RunFacts {
            changed_files: vec![ChangedFileFact {
                path: "already_written.rs".to_owned(),
                kind: ChangedFileKind::Create,
                added: 20,
                removed: 0,
                status: FileChangeStatus::Pending,
            }],
            ..RunFacts::default()
        },
    );
    let stage = BoardStage {
        id: "s1".to_owned(),
        ord: 0,
        title: "Stage".to_owned(),
        status: BoardStageStatus::Running,
        started_at_ms: None,
        finished_at_ms: None,
        tasks: vec![retried.clone()],
    };
    let board = Board {
        session_id: "as_1".to_owned(),
        id: "b_1".to_owned(),
        title: "Board".to_owned(),
        goal: "Goal".to_owned(),
        origin: BoardOrigin::Auto,
        status: BoardStatus::Running,
        created_at_ms: 0,
        updated_at_ms: 0,
        stages: vec![stage.clone()],
    };
    retried.brief = "Finish the task".to_owned();
    let brief = node_brief(&board, &stage, None, &retried);
    assert!(brief.contains("Previous attempt of this node"));
    assert!(brief.contains("<node_facts source=\"previous_attempt\""));
    assert!(brief.contains("already_written.rs (create +20 -0)"));
    assert!(brief.contains("<external_data source=\"previous_attempt\""));
}

#[test]
fn a_node_may_write_only_its_declared_files_and_folders() {
    let declared = vec!["src/a.rs".to_owned(), "docs".to_owned()];
    assert!(declared_write(&declared, "src/a.rs"));
    assert!(declared_write(&declared, "docs/guide/x.md"));
    assert!(!declared_write(&declared, "src/ab.rs"));
    assert!(!declared_write(&declared, "src"));
    assert!(!declared_write(&declared, "docsx/y.md"));
}
