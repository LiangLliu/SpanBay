//! The Runs module and the board modal.

use super::support::*;

#[gpui_kit::test]
fn runs_module_cards_and_board_modal_node_controls(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton};
    use spanbay_desktop::core::app::{agent_board_get_impl, agent_session_create_impl};
    use spanbay_desktop::core::model::agent::board::{
        BoardCaps, BoardCardGroup, BoardDraft, BoardOrigin, BoardSessionCard, BoardStageDraft,
        BoardStatus, BoardTaskDraft, BoardTaskStatus,
    };
    use spanbay_desktop::core::model::agent::{AgentSessionInput, NodeFunction};
    use spanbay_desktop::core::store;

    use crate::views::runs::{RunsHandoff, RunsView, WorkflowMonitorModal};

    let rt = open_runtime(cx);

    // 1. Runs module: one card per chat in four groups; a click asks for the board modal.
    let card = |sid: &str, status: BoardStatus, updated: i64| BoardSessionCard {
        session_id: sid.to_owned(),
        session_title: format!("Chat {sid}"),
        board_id: format!("b-{sid}"),
        board_title: "Fix".to_owned(),
        status,
        group: status.card_group(),
        done: 1,
        total: 3,
        stage_count: 2,
        current_stage_ord: Some(0),
        current_stage_title: Some("Investigate".to_owned()),
        updated_at_ms: updated,
        stages: vec![
            vec![BoardTaskStatus::Done],
            vec![BoardTaskStatus::Running, BoardTaskStatus::Pending],
        ],
        workspace_dir: Some("~/me/SpanBay".to_owned()),
        running: 1,
        concurrency: 3,
        waiting: 1,
    };
    let (runs, runs_visual) = cx.add_window_view(RunsView::new);
    // Let the initial (empty) card load land first so it cannot replace the sample cards.
    expect_soon(runs_visual, |runs_visual| {
        runs_visual.read(|cx| runs.read(cx).cards_task.is_none())
    });
    runs_visual.update(|window, cx| {
        runs.update(cx, |v, cx| {
            v.boards.set_cards(vec![
                card("run", BoardStatus::Running, 3),
                card("err", BoardStatus::Error, 2),
                card("int", BoardStatus::Interrupted, 1),
            ]);
            cx.notify();
        });
        redraw(window, cx);
        let groups: Vec<(BoardCardGroup, usize)> = runs
            .read(cx)
            .boards
            .card_groups()
            .iter()
            .map(|g| (g.group, g.cards.len()))
            .collect();
        assert_eq!(
            groups,
            [
                (BoardCardGroup::Running, 1),
                (BoardCardGroup::Attention, 1),
                (BoardCardGroup::Paused, 1),
                (BoardCardGroup::Done, 0),
            ]
        );
    });
    for sid in ["run", "err", "int"] {
        assert!(
            test_bounds(runs_visual, &format!("runs-card-{sid}")).is_some(),
            "card {sid} is drawn"
        );
    }
    let center = test_bounds(runs_visual, "runs-card-err")
        .expect("err card")
        .center();
    runs_visual.simulate_click(center, Modifiers::none());
    runs_visual.update(|_, cx| {
        assert!(matches!(
            runs.read(cx).take_pending_handoff(),
            Some(RunsHandoff::OpenBoardModal { session_id, title })
                if session_id == "err" && title == "Chat err"
        ));
    });

    // 2. Board modal over a stored board: stages, a node card, and the skip control.
    let session =
        agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
    let node = |key: &str, deps: &[&str]| BoardTaskDraft {
        key: key.to_owned(),
        title: format!("Do {key}"),
        brief: String::new(),
        function: NodeFunction::Implementer,
        model_role: None,
        kind: None,
        depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
        writes: Vec::new(),
    };
    let draft = BoardDraft {
        title: "Fix the gateway".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages: vec![BoardStageDraft {
            title: "Implement".to_owned(),
            tasks: vec![node("a", &[]), node("b", &["a"])],
        }],
    };
    let caps = BoardCaps {
        stages: 10,
        nodes: 50,
    };
    let sid = session.id.clone();
    let board = rt
        .state()
        .db()
        .write(|tx| {
            let board = store::agent::replace_board(tx, &sid, &draft, caps, 1)?;
            store::agent::set_board_status(tx, &sid, BoardStatus::Paused, 2)?;
            Ok::<_, store::StorageError>(board)
        })
        .expect("board");
    let task_a = board.stages[0].tasks[0].id.clone();

    let (modal, visual) = cx.add_window_view(WorkflowMonitorModal::new);
    visual.update(|_, cx| {
        modal.update(cx, |m, cx| {
            m.open_for_session(session.id.clone(), "Gateway chat".to_owned(), cx)
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| modal.read(cx).boards.open_board().is_some())
    });
    visual.update(|window, cx| {
        let stage_id = modal
            .read(cx)
            .boards
            .open_board()
            .expect("board loaded")
            .board
            .stages[0]
            .id
            .clone();
        modal.update(cx, |m, cx| m.toggle_stage(&stage_id, cx));
        redraw(window, cx);
    });
    let node_center = test_bounds(visual, &format!("wf-node-{task_a}"))
        .expect("node card")
        .center();
    visual.simulate_click(node_center, Modifiers::none());
    visual.update(|window, cx| {
        assert_eq!(
            modal
                .read(cx)
                .boards
                .open_board()
                .and_then(|o| o.selected_task_id.as_deref()),
            Some(task_a.as_str())
        );
        redraw(window, cx);
    });
    let skip = test_bounds(visual, "wf-node-skip")
        .expect("skip control")
        .center();
    visual.simulate_mouse_down(skip, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(skip, MouseButton::Left, Modifiers::none());
    let skipped = |rt: &DesktopRuntime| {
        agent_board_get_impl(rt.state(), &session.id)
            .expect("read")
            .expect("board")
    };
    expect_soon(visual, |_| {
        skipped(&rt).board.stages[0].tasks[0].status == BoardTaskStatus::Skipped
    });
    let stored = skipped(&rt);
    assert_eq!(
        stored.board.stages[0].tasks[0].status,
        BoardTaskStatus::Skipped,
        "the skip control skips that node"
    );
    assert_eq!(
        stored.board.stages[0].tasks[1].status,
        BoardTaskStatus::Pending
    );
    visual.update(|_, cx| {
        assert!(modal.update(cx, |m, cx| m.dismiss_inner_or_close(cx)));
        assert!(!modal.read(cx).is_open());
    });

    rt.shutdown_blocking();
}

/// A `has_board` read that started before a board event and returns late (with the old
/// "no board") must not disable the header button the event enabled.
#[gpui_kit::test]
fn a_late_has_board_read_cannot_undo_a_board_event(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::dto::{BoardEvent, BoardEventKind};
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::board::{
        BoardCaps, BoardDraft, BoardOrigin, BoardStageDraft, BoardTaskDraft,
    };
    use spanbay_desktop::core::model::agent::{AgentSessionInput, NodeFunction};
    use spanbay_desktop::core::store;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = "s-late".into();
            v.load_has_board(cx);
            v.on_board_events(
                &[BoardEvent {
                    session_id: "s-late".into(),
                    board_id: "b-1".into(),
                    kind: BoardEventKind::Replaced,
                }],
                cx,
            );
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).pending_task_count() == 0)
    });
    assert!(visual.read(|cx| view.read(cx).has_board));

    // A read for a chat that has a board, overtaken by switching to a new (empty) chat, must
    // not light the new chat's button.
    let session =
        agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
    let draft = BoardDraft {
        title: "Fix".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages: vec![BoardStageDraft {
            title: "Do".to_owned(),
            tasks: vec![BoardTaskDraft {
                key: "a".to_owned(),
                title: "Do a".to_owned(),
                brief: String::new(),
                function: NodeFunction::Implementer,
                model_role: None,
                kind: None,
                depends_on: Vec::new(),
                writes: Vec::new(),
            }],
        }],
    };
    let sid = session.id.clone();
    rt.state()
        .db()
        .write(|tx| {
            store::agent::replace_board(
                tx,
                &sid,
                &draft,
                BoardCaps {
                    stages: 10,
                    nodes: 50,
                },
                1,
            )
        })
        .expect("board");
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = session.id.clone();
            v.load_has_board(cx);
            v.thread.session_id = String::new();
            v.load_has_board(cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).pending_task_count() == 0)
    });
    assert!(!visual.read(|cx| view.read(cx).has_board));

    rt.shutdown_blocking();
}

/// The run board's replace and change confirm cards answer their question gate in the core:
/// confirm and treat-as-change on replace cards, keep on the change card.
#[gpui_kit::test]
fn board_confirm_cards_answer_their_gates(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::agent::gate::{GateAnswer, GateKind, GatePayload, GateRequest};
    use spanbay_desktop::core::model::agent::board::{BoardGate, BoardGateNode};
    use spanbay_desktop::core::model::agent::{
        AgentQuestionAnswer, HumanGateBody, HumanGateDto, HumanGateKind, QuestionOption,
    };

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    // No stored session on purpose: with none, the chat never auto-opens one and resets the
    // gates under the test; answering a gate does not look the session up.
    let session_id = "s-board-gate".to_owned();
    let gate = |id: &str, board: BoardGate| HumanGateDto {
        id: id.to_owned(),
        run_id: "r-board".to_owned(),
        call_id: id.to_owned(),
        kind: HumanGateKind::Question,
        created_at_ms: 1_000,
        body: HumanGateBody::Question {
            question: "Replace the board?".to_owned(),
            options: ["Confirm", "Keep", "As a change"]
                .into_iter()
                .map(|label| QuestionOption {
                    label: label.to_owned(),
                    detail: None,
                })
                .collect(),
            multi: false,
            board: Some(board),
        },
    };
    let replace = gate("c-replace", BoardGate::Replace { done: 2, total: 5 });
    let replace_as_change = gate("c-replace-2", BoardGate::Replace { done: 2, total: 5 });
    let change = gate(
        "c-change",
        BoardGate::Change {
            kept_done_stages: 1,
            added: vec![BoardGateNode {
                stage: 3,
                title: "Regress the 429 mock".to_owned(),
            }],
            edited: vec!["Cap the backoff".to_owned()],
            rework: vec![],
            dropped: vec!["Summarise changes".to_owned()],
        },
    );
    let mut tickets: Vec<_> = [&replace, &replace_as_change, &change]
        .into_iter()
        .map(|dto| {
            rt.state()
                .agent
                .gates
                .open(GateRequest {
                    gate_id: dto.id.clone(),
                    run_id: dto.run_id.clone(),
                    session_id: session_id.clone(),
                    kind: GateKind::Question,
                    payload: GatePayload::Question(dto.clone()),
                    opened_ms: 1_000,
                })
                .expect("gate opens")
        })
        .collect();

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = session_id.clone();
            v.thread.open_gates = vec![
                ("r-board".to_owned(), replace.clone()),
                ("r-board".to_owned(), replace_as_change.clone()),
                ("r-board".to_owned(), change.clone()),
            ];
            cx.notify();
        });
        redraw(window, cx);
    });

    assert!(
        test_bounds(visual, "board-gate-change-c-change").is_none(),
        "only the replace card offers treat-as-change"
    );
    let mut answer = |key: &str, call_id: &str| {
        let at = test_bounds(visual, key).expect("gate button").center();
        visual.simulate_click(at, Modifiers::none());
        expect_soon(visual, |visual| {
            visual.read(|cx| {
                !view
                    .read(cx)
                    .thread
                    .open_gates
                    .iter()
                    .any(|(_, g)| g.call_id == call_id)
            })
        });
        assert!(
            rt.state()
                .agent
                .gates
                .begin_answer("r-board", call_id)
                .is_none(),
            "{call_id} was answered in the core"
        );
        visual.update(|window, cx| {
            redraw(window, cx);
        });
    };
    answer("board-gate-confirm-c-replace", "c-replace");
    answer("board-gate-change-c-replace-2", "c-replace-2");
    answer("board-gate-keep-c-change", "c-change");
    assert!(visual.read(|cx| view.read(cx).thread.open_gates.is_empty()));
    // Replace = option 1, treat as a change = option 3, keep = option 2; never "Other" or skip.
    for (ticket, choice) in tickets.iter_mut().zip([1u8, 3, 2]) {
        assert_eq!(
            ticket.try_answer(),
            Some(GateAnswer::Question(AgentQuestionAnswer {
                choices: vec![choice],
                other: None,
                skipped: false,
            }))
        );
    }

    rt.shutdown_blocking();
}
