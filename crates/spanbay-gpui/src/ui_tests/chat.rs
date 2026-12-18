//! Chat: modes, approval and gate cards, tool traces, review, turn folding and bindings.

use super::support::*;

#[gpui_kit::test]
fn chat_workbench_modes_gates_and_modals(cx: &mut TestAppContext) {
    use crate::views::chat::{ChatHandoff, ChatModal, ChatSidebarMode, ChatView};

    let rt = open_runtime(cx);

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    visual.update(|window, cx| {
        for mode in [ChatSidebarMode::Time, ChatSidebarMode::Trash] {
            view.update(cx, |v, cx| {
                v.sidebar_mode = mode;
                cx.notify();
            });
            window.refresh();
        }

        view.update(cx, |v, cx| {
            v.sidebar_mode = ChatSidebarMode::Time;
            v.plan_mode = true;
            cx.notify();
        });
        window.refresh();

        // Exercise FullAccessConfirm and ChatInstructions modals + Esc.
        for modal in [
            ChatModal::FullAccessConfirm {
                acknowledged: false,
            },
            ChatModal::ChatInstructions,
        ] {
            view.update(cx, |v, cx| {
                v.active_modal = Some(modal);
                cx.notify();
            });
            window.refresh();
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            assert!(view.read(cx).active_modal.is_none());
        }

        // The header board button works only once the chat has a board.
        view.update(cx, |v, cx| {
            v.thread.session_id = "s-wf-1".into();
            v.has_board = false;
            v.open_board_modal(cx);
        });
        redraw(window, cx);
        assert!(view.read(cx).take_pending_handoff().is_none());
        view.update(cx, |v, cx| {
            v.has_board = true;
            v.open_board_modal(cx);
        });
        redraw(window, cx);
        assert!(matches!(
            view.read(cx).take_pending_handoff(),
            Some(ChatHandoff::OpenBoardModal { session_id, .. }) if session_id == "s-wf-1"
        ));

        // Exercise 2-row header, simplified 6-item metrics footer, and stick-to-bottom toggle.
        view.update(cx, |v, cx| {
            use spanbay_desktop::core::model::agent::{AgentMessage, AgentRole};
            use spanbay_desktop::core::model::hub::{HubPart, HubUsage};
            v.thread.title = "修复网关 429 熔断与退避".into();
            v.thread.context_limit_tokens = Some(128_000);
            let mut msg = AgentMessage {
                id: "m-assist-stats".into(),
                session_id: "s-1".into(),
                run_id: Some("r-wf-1".into()),
                seq: 2,
                role: AgentRole::Assistant,
                parts: vec![HubPart::text("已拆分 429 退避策略。")],
                attachments: Vec::new(),
                model: Some("deepseek/deepseek-v4-pro".into()),
                usage: Some(HubUsage {
                    input_tokens: Some(18_400),
                    output_tokens: Some(1_120),
                    cached_input_tokens: Some(12_000),
                    cache_write_tokens: None,
                    reasoning_tokens: Some(420),
                    ..HubUsage::default()
                }),
                partial: false,
                cost_micro_usd: 18_500,
                cost_currency: Some("USD".into()),
                meta: Default::default(),
                error: None,
                created_at_ms: 1000,
            };
            msg.meta.ttft_ms = Some(620);
            msg.meta.stream_ms = Some(3_680);
            v.thread.messages.push(msg);
            v.turn_inputs_version += 1;
            cx.notify();
        });
    });

    // The thread is a virtual list: it tails new output, leaving the tail keeps the
    // viewport, and Jump to latest follows again.
    visual.run_until_parked();
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.list_state.item_count() >= 1);
            assert!(v.list_state.is_following_tail());
            v.list_state.set_follow_mode(gpui_kit::FollowMode::Normal);
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(!visual.read(|cx| view.read(cx).list_state.is_following_tail()));
    visual.update(|_, cx| view.update(cx, |v, cx| v.jump_to_latest(cx)));
    visual.run_until_parked();
    assert!(visual.read(|cx| view.read(cx).list_state.is_following_tail()));

    rt.shutdown_blocking();
}

/// Without any usable model the composer does not send: the draft stays, no chat is created
/// and the localized hint shows where the composer reports status.
#[gpui_kit::test]
fn chat_without_a_usable_model_keeps_the_draft_and_shows_the_hint(cx: &mut TestAppContext) {
    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            assert!(v.available_models.is_empty());
            v.composer
                .update(cx, |c, cx| c.set_value("hello", window, cx));
            v.send_message(window, cx);
        });
        window.refresh();
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        let hint = crate::ui::tr(cx).chat().composer_no_model_hint();
        let v = view.read(cx);
        assert_eq!(v.composer.read(cx).value().as_ref(), "hello");
        assert!(v.thread.session_id.is_empty() && !v.is_submitting());
        assert_eq!(
            v.status_msg.as_ref().map(|(_, msg)| msg.as_str()),
            Some(hint)
        );
    });
    assert!(
        spanbay_desktop::core::app::agent_session_list(rt.state(), None, None, None)
            .expect("list chats")
            .sessions
            .is_empty()
    );
    rt.shutdown_blocking();
}

/// B2 chat surfaces: structured approval card, cancelled run marker (no error banner), todo
/// panel with a failed task, search hits, and Esc on the focused approval card denying it.
#[gpui_kit::test]
fn chat_approval_preview_cancel_marker_todos_and_search(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::agent::permissions::OperatorHit;
    use spanbay_desktop::core::model::agent::{
        AgentRole, AgentRunKind, AgentRunStatus, AgentRunSummary, AgentTodoItem, AgentTodoStatus,
        ApprovalCard, ApprovalScope, LiveApprovalRequest, RiskLevel, RiskTag, SessionSearchHit,
        ToolApprovalPreview, ToolClass,
    };
    use spanbay_desktop::core::model::hub::{HubPart, HubUsage};
    use spanbay_desktop::state::LiveApproval;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    bind_default_shortcuts(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    let cmd = "echo 你好\n\nrm -rf build && echo 完成\n";
    let request = LiveApprovalRequest {
        arguments: serde_json::json!({ "command": cmd }).to_string(),
        class: ToolClass::Exec,
        read_only: false,
        destructive: true,
        reason: "deletes files".to_owned(),
        preview: Some(ToolApprovalPreview::Command {
            cmd: cmd.to_owned(),
            cwd: "/tmp/work".to_owned(),
        }),
        risk: RiskLevel::High,
        summary: "Run rm -rf build".to_owned(),
        full_text: None,
        card: Some(Box::new(ApprovalCard {
            risk: RiskLevel::High,
            risk_reason: Some("deletes files".to_owned()),
            tags: vec![RiskTag::ChainedCommand],
            operators: vec![
                OperatorHit {
                    op: "\\n".to_owned(),
                    start: 7,
                },
                OperatorHit {
                    op: "\\n".to_owned(),
                    start: 8,
                },
                OperatorHit {
                    op: "&&".to_owned(),
                    start: 22,
                },
                OperatorHit {
                    op: "\\n".to_owned(),
                    start: 32,
                },
            ],
            why: None,
            rule_not_used: Some("cargo test *".to_owned()),
            summary: "Run rm -rf build".to_owned(),
            offered_scopes: vec![ApprovalScope::Once, ApprovalScope::Session],
            rule_label: None,
            scope_disabled_reason: None,
            layer: Some("forced_ask".to_owned()),
            why_code: Some("protected_path".to_owned()),
        })),
        requested_at_ms: 1_000,
    };
    let run = AgentRunSummary {
        run_id: "r-cancel".to_owned(),
        session_id: "s-b2".to_owned(),
        kind: AgentRunKind::Main,
        parent_run_id: None,
        parent_call_id: None,
        status: AgentRunStatus::Cancelled,
        model_label: "deepseek/reasoner".to_owned(),
        target: None,
        iterations: 2,
        usage: HubUsage::default(),
        cost_micro_usd: 0,
        started_at_ms: 1_000,
        finished_at_ms: Some(2_000),
        last_event_ms: Some(2_000),
        last_step: None,
        stop_reason: None,
        error_kind: None,
        error: None,
        last_seq: 0,
        role: None,
        status_detail: None,
        resume: None,
        cost_currency: None,
        failure: None,
        cap_inapplicable: None,
    };

    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = "s-b2".to_owned();
            v.thread.messages = vec![chat_msg(
                "m-u1",
                "s-b2",
                Some("r-cancel"),
                1,
                AgentRole::User,
                vec![HubPart::text("clean the build folder")],
            )];
            v.thread.active_run = Some(run.clone());
            v.thread.pending_approvals = vec![LiveApproval::new(
                "r-live".to_owned(),
                "call-rm".to_owned(),
                "shell".to_owned(),
                request.clone(),
            )];
            v.turn_inputs_version += 1;
            v.thread.todos = vec![
                AgentTodoItem {
                    id: "t1".to_owned(),
                    content: "Find build outputs".to_owned(),
                    status: AgentTodoStatus::Completed,
                },
                AgentTodoItem {
                    id: "t2".to_owned(),
                    content: "Delete them".to_owned(),
                    status: AgentTodoStatus::Cancelled,
                },
            ];
            v.todos_open = true;
            v.search_hits = vec![SessionSearchHit {
                session_id: "s-b2".to_owned(),
                message_id: "m-u1".to_owned(),
                title: "Build cleanup".to_owned(),
                snippet: "clean the [build] folder".to_owned(),
                ts_ms: 1_000,
                updated_at_ms: 1_000,
                in_tool_output: false,
            }];
            cx.notify();
        });
    });
    visual.run_until_parked();

    // A cancelled run ends with a marker row and never with an error banner: the user
    // message plus the marker.
    visual.read(|cx| {
        let v = view.read(cx);
        assert!(v.thread.last_error.is_none());
        assert!(v.list_state.item_count() >= 2);
    });

    // Esc on the focused first approval card denies it without a reason and hands focus back
    // to the composer; the card stays until the core reports the resolution.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            window.focus(&v.approval_focus, cx);
        });
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert!(!view.read(cx).approval_focus.is_focused(window));
    });

    rt.shutdown_blocking();
}

/// Prototype interaction contracts: scope modal radio + save, approval result line,
/// viewer actual-size toggle, Esc on plan card = keep planning, digit keys on question gate.
#[gpui_kit::test]
fn chat_prototype_interactions_scope_viewer_and_gate_keys(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
    use spanbay_desktop::core::model::agent::approvals::RuleContext;
    use spanbay_desktop::core::model::agent::{
        ApprovalCard, ApprovalDecision, ApprovalScope, HumanGateBody, HumanGateDto, HumanGateKind,
        LiveApprovalRequest, QuestionOption, RiskLevel, ToolClass,
    };
    use spanbay_desktop::state::LiveApproval;

    use crate::views::chat::{ChatModal, ChatView, ImageViewerSource};
    use gpui_kit::Focusable as _;
    let rt = open_runtime(cx);
    bind_default_shortcuts(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    // 1. Scope modal: radio ignores unoffered scope, selects offered scope, confirm records
    //    the approval result banner and closes the modal.
    let appr = LiveApproval::new(
        "r-scope".to_owned(),
        "call-scope".to_owned(),
        "shell".to_owned(),
        LiveApprovalRequest {
            arguments: r#"{"command":"cargo test"}"#.to_owned(),
            class: ToolClass::Exec,
            read_only: false,
            destructive: false,
            reason: "mode".to_owned(),
            preview: None,
            risk: RiskLevel::Medium,
            summary: "Run cargo test".to_owned(),
            full_text: None,
            card: Some(Box::new(ApprovalCard {
                risk: RiskLevel::Medium,
                risk_reason: None,
                tags: Vec::new(),
                operators: Vec::new(),
                why: None,
                rule_not_used: None,
                summary: "Run cargo test".to_owned(),
                offered_scopes: vec![ApprovalScope::Once, ApprovalScope::Session],
                rule_label: Some("cargo test *".to_owned()),
                scope_disabled_reason: Some("folder rule unavailable".to_owned()),
                layer: Some("mode_default".to_owned()),
                why_code: None,
            })),
            requested_at_ms: 1_000,
        },
    );
    // 1a. P1-10a: The ScopeApproval modal opened from the focused approval card takes focus,
    //     so Esc reaches the modal (AppShell's CloseOverlay closes it) and never the card
    //     underneath: the approval is not denied.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.pending_approvals = vec![appr.clone()];
            v.active_modal = Some(ChatModal::ScopeApproval {
                appr: Box::new(appr.clone()),
                selected: ApprovalScope::Once,
            });
            window.focus(&v.approval_focus, cx);
            cx.notify();
        });
        window.refresh();
    });
    visual.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert!(
            !view.read(cx).approval_focus.is_focused(window),
            "the open modal owns focus, not the approval card"
        );
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            v.last_approval_notice.is_none(),
            "Esc with modal open must not deny the underlying approval card"
        );
        assert_eq!(v.thread.pending_approvals.len(), 1);
    });
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.dismiss_modal_if_open(cx);
        });
    });

    // Register a live approval ticket in the core so `agent_approval_answer` returns
    // `Ok(true)` (P1-10: `last_approval_notice` is only recorded on an accepted answer).
    let scope_session = seed_chat_session(&rt, None, None, None);
    let _scope_ticket = rt
        .state()
        .agent
        .approvals
        .register(
            PendingApprovalSummary {
                run_id: "r-scope".to_owned(),
                session_id: scope_session.id.clone(),
                call_id: "call-scope".to_owned(),
                tool: "shell".to_owned(),
                reason: "mode".to_owned(),
                preview: None,
                requested_ms: 1_000,
                risk: "medium".to_owned(),
                summary: "Run cargo test".to_owned(),
                full_text: None,
                card: appr.request.card.as_deref().cloned(),
            },
            RuleContext {
                session_id: scope_session.id.clone(),
                workspace_dir: None,
                tool: "shell".to_owned(),
                pattern: Some("cargo test *".to_owned()),
                offered: vec![ApprovalScope::Once, ApprovalScope::Session],
            },
        )
        .expect("approval ticket");
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = scope_session.id.clone();
            v.active_modal = Some(ChatModal::ScopeApproval {
                appr: Box::new(appr.clone()),
                selected: ApprovalScope::Once,
            });
            cx.notify();
        });
        window.refresh();
        view.update(cx, |v, cx| {
            // Unoffered scope must stay rejected.
            v.select_scope_approval(ApprovalScope::WorkspacePattern, cx);
            assert!(matches!(
                v.active_modal,
                Some(ChatModal::ScopeApproval {
                    selected: ApprovalScope::Once,
                    ..
                })
            ));
            // Offered scope updates selection; Save & allow submits and leaves result line.
            v.select_scope_approval(ApprovalScope::Session, cx);
            assert!(matches!(
                v.active_modal,
                Some(ChatModal::ScopeApproval {
                    selected: ApprovalScope::Session,
                    ..
                })
            ));
            v.confirm_scope_approval(cx);
        });
        window.refresh();
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).last_approval_notice.is_some())
    });
    visual.read(|cx| {
        let v = view.read(cx);
        assert!(v.active_modal.is_none());
        let notice = v
            .last_approval_notice
            .as_ref()
            .expect("approval result banner should be recorded");
        assert_eq!(notice.call_id, "call-scope");
        assert_eq!(notice.decision, ApprovalDecision::Allow);
        assert_eq!(notice.scope, ApprovalScope::Session);
    });
    // 2. Image viewer actual-size toggle renders cleanly in both Fit and Actual modes.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.active_modal = Some(ChatModal::ImageViewer {
                key: "img-test".to_owned(),
                title: "shot.png".to_owned(),
                meta: "1440×900 · 179 KB".to_owned(),
                dims: Some((1440, 900)),
                actual: false,
                source: Some(ImageViewerSource::Attachment("att-1".to_owned())),
            });
            cx.notify();
        });
        window.refresh();
        view.update(cx, |v, cx| v.set_image_viewer_actual(true, cx));
        assert!(matches!(
            view.read(cx).active_modal,
            Some(ChatModal::ImageViewer { actual: true, .. })
        ));
        window.refresh();
        view.update(cx, |v, cx| v.set_image_viewer_actual(false, cx));
        assert!(matches!(
            view.read(cx).active_modal,
            Some(ChatModal::ImageViewer { actual: false, .. })
        ));
        view.update(cx, |v, cx| {
            v.active_modal = None;
            cx.notify();
        });
    });

    // 3. Esc on focused plan gate triggers Keep planning (sets plan_revising + focuses composer).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.open_gates = vec![(
                "r-plan".to_owned(),
                HumanGateDto {
                    id: "g-plan-1".to_owned(),
                    run_id: "r-plan".to_owned(),
                    call_id: "c-plan-1".to_owned(),
                    kind: HumanGateKind::Plan,
                    created_at_ms: 1_000,
                    body: HumanGateBody::Plan {
                        markdown: "## Plan\n1. Fix router".to_owned(),
                        title: Some("Fix 429 backoff".to_owned()),
                        steps: 1,
                        board: None,
                    },
                },
            )];
            cx.notify();
        });
        window.refresh();
        view.update(cx, |v, cx| window.focus(&v.gate_focus, cx));
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|window, cx| {
        let v = view.read(cx);
        assert!(v.plan_revising, "Esc on plan card must enter Keep planning");
        assert!(!v.gate_focus.is_focused(window));
    });

    // 4. Number keys on focused question gate toggle options (1..=N; out-of-range ignored).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.plan_revising = false;
            v.thread.open_gates = vec![(
                "r-q".to_owned(),
                HumanGateDto {
                    id: "g-q-1".to_owned(),
                    run_id: "r-q".to_owned(),
                    call_id: "c-q-1".to_owned(),
                    kind: HumanGateKind::Question,
                    created_at_ms: 1_000,
                    body: HumanGateBody::Question {
                        question: "Switch to fallback?".to_owned(),
                        options: vec![
                            QuestionOption {
                                label: "Switch".to_owned(),
                                detail: None,
                            },
                            QuestionOption {
                                label: "Retry only".to_owned(),
                                detail: None,
                            },
                        ],
                        multi: false,
                        board: None,
                    },
                },
            )];
            cx.notify();
        });
        window.refresh();
        view.update(cx, |v, cx| window.focus(&v.gate_focus, cx));
    });
    visual.simulate_keystrokes("2");
    visual.run_until_parked();
    visual.read(|cx| {
        assert_eq!(
            view.read(cx).question_draft_choices.get("c-q-1"),
            Some(&vec![2])
        );
    });
    visual.simulate_keystrokes("9");
    visual.run_until_parked();
    visual.read(|cx| {
        assert_eq!(
            view.read(cx).question_draft_choices.get("c-q-1"),
            Some(&vec![2]),
            "out-of-range digit must not alter choices"
        );
    });
    // Pressing the selected single-choice digit again deselects it; pressing it again reselects.
    visual.simulate_keystrokes("2");
    visual.run_until_parked();
    visual.read(|cx| {
        assert_eq!(
            view.read(cx).question_draft_choices.get("c-q-1"),
            Some(&Vec::<u8>::new()),
            "clicking/pressing active single-choice option must deselect it"
        );
    });
    visual.simulate_keystrokes("2");
    visual.run_until_parked();
    // 4b. Esc inside the question's "Other" input leaves the field and focuses `gate_focus`
    //     without skipping the question; a second Esc on the card skips the question.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            let inp = v
                .question_other_inputs
                .get("c-q-1")
                .map_or(&v.question_other_input, |q| &q.input)
                .clone();
            inp.update(cx, |inp, cx| inp.focus(window, cx));
            assert!(inp.read(cx).focus_handle(cx).is_focused(window));
        });
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|window, cx| {
        let v = view.read(cx);
        let inp = v
            .question_other_inputs
            .get("c-q-1")
            .map_or(&v.question_other_input, |q| &q.input);
        assert!(
            !inp.read(cx).focus_handle(cx).is_focused(window),
            "Esc inside question other input must leave the field"
        );
        assert!(
            v.gate_focus.is_focused(window),
            "Esc inside question other input must return focus to the gate card"
        );
        assert_eq!(
            v.thread.open_gates.len(),
            1,
            "Esc inside question other input must not skip the question"
        );
    });

    // 5. Search scroll (3a): a hit pointing at a Tool message maps to the nearest preceding
    //    rendered message, and a missing target id still clears `pending_scroll_message_id`.
    visual.update(|window, cx| {
        use spanbay_desktop::core::model::agent::AgentRole;
        use spanbay_desktop::core::model::hub::HubPart;
        view.update(cx, |v, cx| {
            v.thread.open_gates.clear();
            v.thread.messages = vec![
                chat_msg(
                    "m-u-hit",
                    "s-hit",
                    None,
                    1,
                    AgentRole::User,
                    vec![HubPart::text("check logs")],
                ),
                chat_msg(
                    "m-a-hit",
                    "s-hit",
                    None,
                    2,
                    AgentRole::Assistant,
                    vec![HubPart::ToolCall {
                        id: "call-1".to_owned(),
                        name: "grep".to_owned(),
                        arguments: r#"{"pattern":"429"}"#.to_owned(),
                        signature: None,
                        origin: None,
                    }],
                ),
                chat_msg(
                    "m-tool-hit",
                    "s-hit",
                    None,
                    3,
                    AgentRole::Tool,
                    vec![HubPart::ToolResult {
                        call_id: "call-1".to_owned(),
                        name: Some("grep".to_owned()),
                        content: vec![HubPart::text("retry-after: 2")],
                        is_error: false,
                    }],
                ),
            ];
            // Pad with enough later turns so `m-tool-hit` sits above the viewport bottom
            // and jumping to it genuinely pauses tail-following.
            for seq in 4..=30 {
                v.thread.messages.push(chat_msg(
                    &format!("m-pad-{seq}"),
                    "s-hit",
                    None,
                    seq,
                    AgentRole::User,
                    vec![HubPart::text(format!("follow-up message {seq}"))],
                ));
            }
            v.turn_inputs_version += 1;
            v.list_state.set_follow_mode(gpui_kit::FollowMode::Tail);
            v.pending_scroll_message_id = Some("m-tool-hit".to_owned());
            cx.notify();
        });
        redraw(window, cx);
        assert!(view.read(cx).pending_scroll_message_id.is_none());
        assert!(
            !view.read(cx).list_state.is_following_tail(),
            "scrolling to a tool-message hit must switch out of tail-follow and reveal its parent assistant row"
        );

        // Missing target id must still clear `pending_scroll_message_id`.
        view.update(cx, |v, cx| {
            v.pending_scroll_message_id = Some("m-nonexistent".to_owned());
            cx.notify();
        });
        redraw(window, cx);
        assert!(view.read(cx).pending_scroll_message_id.is_none());
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_workspace_and_folder_binding_lifecycle(cx: &mut TestAppContext) {
    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);

    let ws_a = workspace_create(rt.state(), "ws_alpha".into(), "test".into()).expect("ws_a");
    let env_a = seed_environment(&rt, "env_dev", ws_a.id.as_str(), "Dev", None);
    let ws_b = workspace_create(rt.state(), "ws_beta".into(), "Ops".into()).expect("ws_b");
    let env_b = seed_environment(&rt, "env_prod", ws_b.id.as_str(), "Prod", None);

    let folder = tempfile::tempdir().expect("temp project dir");
    let canonical_folder = std::fs::canonicalize(folder.path())
        .expect("canonical temp dir")
        .to_string_lossy()
        .into_owned();

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    // 1. Seed active workspace + environment from Shell, then bind a folder BEFORE any session exists.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_active_binding(
                Some(ws_a.id.as_str().to_owned()),
                Some(env_a.id.clone()),
                cx,
            );
            v.bind_folder_path(folder.path().to_string_lossy().into_owned(), cx);
        });
    });

    expect_soon(visual, |visual| {
        visual.read(|cx| {
            view.read(cx).session.as_ref().is_some_and(|s| {
                s.workspace_dir.as_deref() == Some(canonical_folder.as_str())
                    && s.spanbay_workspace_id.as_deref() == Some("ws_alpha")
            })
        })
    });

    let first_session_id = visual.update(|window, cx| {
        let v = view.read(cx);
        let s = v
            .session
            .as_ref()
            .expect("binding folder on empty chat must create a session");
        assert_eq!(s.workspace_dir.as_deref(), Some(canonical_folder.as_str()));
        assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_alpha"));
        assert_eq!(s.spanbay_environment_id.as_deref(), Some("env_dev"));
        assert!(
            v.environments.iter().any(|e| e.id == env_a.id),
            "bound workspace environments must load automatically"
        );
        let sid = s.id.clone();
        redraw(window, cx);
        sid
    });

    // 2. Rebind the idle chat to ws_beta (clearing env_id) and confirm environments refresh.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.bind_workspace_env(ws_b.id.as_str().to_owned(), None, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            let v = view.read(cx);
            v.session
                .as_ref()
                .is_some_and(|s| s.spanbay_workspace_id.as_deref() == Some("ws_beta"))
                && v.environments.iter().any(|e| e.id == env_b.id)
        })
    });
    visual.update(|window, cx| {
        let v = view.read(cx);
        let s = v.session.as_ref().expect("session present after rebind");
        assert_eq!(s.id, first_session_id);
        assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_beta"));
        assert_eq!(s.spanbay_environment_id, None);
        assert!(v.environments.iter().any(|e| e.id == env_b.id));
        redraw(window, cx);
    });

    // 3. Switching Shell's active workspace keeps the existing bound chat untouched, while a
    //    brand-new chat inherits the newly active workspace.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_active_workspace(Some(ws_a.id.as_str().to_owned()), cx);
        });
        assert_eq!(
            view.read(cx)
                .session
                .as_ref()
                .and_then(|s| s.spanbay_workspace_id.as_deref()),
            Some("ws_beta"),
            "switching shell workspace must not redirect an already-bound chat"
        );
        view.update(cx, |v, cx| v.create_session(cx));
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            view.read(cx).session.as_ref().is_some_and(|s| {
                s.id != first_session_id && s.spanbay_workspace_id.as_deref() == Some("ws_alpha")
            })
        })
    });
    visual.update(|_, cx| {
        let s = view.read(cx).session.as_ref().expect("new session");
        assert_ne!(s.id, first_session_id);
        assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_alpha"));
    });

    rt.shutdown_blocking();
}

/// Verifies Plan A tool trace presentation in `ChatView`:
/// - One row per command (`read_file` wrapped in `<external_data>`, plus `shell`),
/// - Expanding a `read_file` step renders cleanly without leaking `<external_data>` tags,
/// - Opening full preview on a non-spilled tool call opens `ChatModal::ToolOutput` directly
///   with cleaned file contents instead of failing with `NotFound`,
/// - Attempting to open an out-of-workspace traversal path reports a validation error.
#[gpui_kit::test]
fn chat_tool_trace_enveloped_read_file_and_inline_preview_modal(cx: &mut gpui_kit::TestAppContext) {
    use spanbay_desktop::core::agent::untrusted::envelope_tags;
    use spanbay_desktop::core::model::agent::AgentRole;
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::state::format_tool_trace;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let temp = tempfile::tempdir().expect("temp workspace folder");
    let folder = temp.path();
    std::fs::write(folder.join("Cargo.toml"), "[package]\nname = \"demo\"\n")
        .expect("write Cargo.toml");

    let (open_tag, close_tag) = envelope_tags("read_file");
    let mut numbered = String::new();
    for i in 1..=22 {
        numbered.push_str(&format!("{i:>6}\tfield_{i} = \"val_{i}\"\n"));
    }
    let enveloped_output = format!("{open_tag}\n{numbered}{close_tag}");

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    let created = seed_chat_session(&rt, Some("Trace test"), Some(folder), None);
    let sid = created.id.clone();

    visual.update(|_, cx| {
        view.update(cx, |chat, cx| {
            chat.thread.session_id = sid.clone();
            chat.session = Some(created.clone());
            chat.thread.messages = vec![
                chat_msg(
                    "m-assistant-1",
                    &sid,
                    Some("r-trace-1"),
                    1,
                    AgentRole::Assistant,
                    vec![
                        HubPart::ToolCall {
                            id: "call_read_1".to_owned(),
                            name: "read_file".to_owned(),
                            arguments: r#"{"path":"Cargo.toml"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "call_shell_1".to_owned(),
                            name: "shell".to_owned(),
                            arguments: r#"{"command":"cargo check"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                    ],
                ),
                chat_msg(
                    "m-tool-1",
                    &sid,
                    Some("r-trace-1"),
                    2,
                    AgentRole::Tool,
                    vec![
                        HubPart::ToolResult {
                            call_id: "call_read_1".to_owned(),
                            name: Some("read_file".to_owned()),
                            content: vec![HubPart::text(enveloped_output.clone())],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "call_shell_1".to_owned(),
                            name: Some("shell".to_owned()),
                            content: vec![HubPart::text("Finished dev profile\n")],
                            is_error: false,
                        },
                    ],
                ),
            ];
            chat.turn_inputs_version += 1;
            cx.notify();
        });
    });

    // Default state (collapsed) and expanded state both paint cleanly.
    visual.update(|window, cx| {
        redraw(window, cx);
        view.update(cx, |chat, cx| {
            chat.toggle_trace("call_read_1".to_owned(), cx);
            chat.toggle_trace("call_shell_1".to_owned(), cx);
        });
        redraw(window, cx);
    });

    // Non-spilled full preview opens cleanly with stripped envelope & plain code.
    let pres = format_tool_trace(
        "read_file",
        r#"{"path":"Cargo.toml"}"#,
        Some(&enveloped_output),
        false,
        false,
        None,
    );
    visual.update(|window, cx| {
        view.update(cx, |chat, cx| {
            chat.open_tool_output(
                "call_read_1".to_owned(),
                "read_file".to_owned(),
                "Read · Cargo.toml".to_owned(),
                pres.cleaned_full_output.clone(),
                false,
                cx,
            );
        });
        assert!(view.read(cx).review_open);
        assert!(view.read(cx).sidebar_collapsed);
        match view.read(cx).review_tool_output.as_ref() {
            Some(out) => {
                assert_eq!(out.call_id, "call_read_1");
                assert!(!out.has_more);
                assert!(!out.content.contains("<external_data"));
                assert!(out.content.contains("field_1 = \"val_1\""));
                assert!(out.content.contains("field_22 = \"val_22\""));
            }
            other => panic!("expected review_tool_output, got {other:?}"),
        }
        assert!(view.read(cx).status_msg.is_none());
        redraw(window, cx);

        // External open rejects traversal outside workspace without panicking.
        view.update(cx, |chat, cx| {
            chat.open_workspace_file_external("../escape.txt".to_owned(), cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).status_msg.is_some())
    });
    visual.update(|_window, cx| {
        assert!(matches!(
            view.read(cx).status_msg.as_ref(),
            Some((crate::ui::Tone::Danger, _))
        ));
    });
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_review_panel_hunk_revert_running_composer_and_density_cycling(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_blob_put;
    use spanbay_desktop::core::model::agent::{
        AgentRunStatus, FileChange, FileChangeKind, FileChangeStatus, QueuedContent,
    };
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::state::TranscriptDensity;
    use spanbay_desktop::state::provisional_run_summary;

    use crate::views::chat::ChatView;

    let temp = tempfile::tempdir().expect("temp review folder");
    let folder = temp.path();
    let ws_dir = folder.join("ws");
    let data_dir = folder.join("data");
    std::fs::create_dir_all(&ws_dir).expect("temp workspace dir");
    std::fs::create_dir_all(&data_dir).expect("create temp data dir");
    let canonical_ws = ws_dir.canonicalize().unwrap_or_else(|_| ws_dir.clone());
    let before = "line1\nold_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nold_bot\nline12\n";
    let after = "line1\nnew_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nnew_bot\nline12\n";
    std::fs::write(canonical_ws.join("router.rs"), after).expect("write router.rs");
    let rt = open_disk_runtime(cx, &data_dir.join("spanbay.sqlite3"));
    let created = seed_chat_session(
        &rt,
        Some("Review & Shell Test"),
        Some(canonical_ws.as_path()),
        None,
    );
    let before_sha = agent_blob_put(rt.state(), before.as_bytes()).expect("store before blob");
    let after_sha = agent_blob_put(rt.state(), after.as_bytes()).expect("compute after sha256");
    let fc = FileChange {
        id: "fc-rv-1".into(),
        session_id: created.id.clone(),
        run_id: "run-rv-1".into(),
        call_id: "call-rv-1".into(),
        path: "router.rs".into(),
        folder: Some(canonical_ws.to_string_lossy().into_owned()),
        kind: FileChangeKind::Edit,
        before_sha256: Some(before_sha),
        after_sha256: Some(after_sha),
        added: 2,
        removed: 2,
        status: FileChangeStatus::Pending,
        created_at_ms: 1000,
    };
    rt.state()
        .db()
        .write(|tx| spanbay_desktop::core::store::agent::insert_file_change(tx, &fc))
        .expect("insert file change");
    let queued = rt
        .state()
        .db()
        .write(|tx| {
            spanbay_desktop::core::store::agent::add_queued_turn(
                tx,
                &created.id,
                &QueuedContent {
                    parts: vec![HubPart::text("initial queued prompt")],
                    skills: Vec::new(),
                    contexts: Vec::new(),
                    board_mode: Default::default(),
                },
            )
        })
        .expect("add queued turn")
        .expect("queue not full");

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    let listed = spanbay_desktop::core::app::agent_session_list(rt.state(), None, None, None)
        .expect("list sessions");
    let summary = listed
        .sessions
        .iter()
        .find(|s| s.id == created.id)
        .expect("created session in list");
    assert_eq!((summary.pending_added, summary.pending_removed), (2, 2));
    // 1. Density cycling: Normal -> Verbose -> Compact -> Normal.
    visual.update(|window, cx| {
        assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
        view.update(cx, |v, cx| v.cycle_density(cx));
        assert_eq!(view.read(cx).density, TranscriptDensity::Verbose);
        view.update(cx, |v, cx| v.cycle_density(cx));
        assert_eq!(view.read(cx).density, TranscriptDensity::Compact);
        view.update(cx, |v, cx| v.cycle_density(cx));
        assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
        redraw(window, cx);
    });

    // 2. Review panel open auto-collapses session list and restores on close; width persists.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = created.id.clone();
            v.session = Some(created.clone());
            v.persisted_changes = vec![fc.clone()];
            v.turn_inputs_version += 1;
            v.open_review(Some("router.rs".into()), cx);
        });
        assert!(view.read(cx).review_open);
        assert!(view.read(cx).sidebar_collapsed);
        assert_eq!(
            view.read(cx).review_selected_path.as_deref(),
            Some("router.rs")
        );
        view.update(cx, |v, cx| v.set_review_panel_width(500.0, cx));
        assert_eq!(view.read(cx).review_panel_width, 500.0);
        redraw(window, cx);
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).review_diff_cache.is_some())
    });

    // 3. Per-hunk revert action reverts hunk 0 while preserving hunk 1.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.revert_change_hunk("fc-rv-1".into(), 0, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            view.read(cx)
                .persisted_changes
                .first()
                .is_some_and(|c| c.added == 1 && c.removed == 1)
        })
    });
    let disk_after_hunk =
        std::fs::read_to_string(canonical_ws.join("router.rs")).expect("read router.rs");
    assert!(disk_after_hunk.contains("old_top\n") && disk_after_hunk.contains("new_bot\n"));

    // 3b. Two changes on one file in the same turn: Net diff hides per-hunk revert while
    //     PerEdit enables it for the latest change; deleted files never show per-hunk revert.
    let fc_second = FileChange {
        id: "fc-rv-2".into(),
        created_at_ms: 1001,
        ..fc.clone()
    };
    let fc_deleted = FileChange {
        id: "fc-rv-del".into(),
        path: "removed.rs".into(),
        after_sha256: None,
        added: 0,
        removed: 5,
        created_at_ms: 1002,
        ..fc.clone()
    };
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.persisted_changes = vec![fc_deleted.clone(), fc_second.clone(), fc.clone()];
            v.turn_inputs_version += 1;
            v.set_review_diff_mode(crate::views::chat::ReviewDiffMode::Net, cx);
        });
        assert!(!view.read(cx).can_revert_hunk_in_current_view("router.rs"));
        assert!(!view.read(cx).can_revert_hunk_in_current_view("removed.rs"));
        view.update(cx, |v, cx| {
            v.set_review_diff_mode(crate::views::chat::ReviewDiffMode::PerEdit, cx);
        });
        assert!(view.read(cx).can_revert_hunk_in_current_view("router.rs"));
        assert!(!view.read(cx).can_revert_hunk_in_current_view("removed.rs"));
        redraw(window, cx);
    });
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.close_review(cx));
        assert!(!view.read(cx).review_open);
        assert!(!view.read(cx).sidebar_collapsed);
        redraw(window, cx);
    });

    // 4. Running composer shows Stop and queue/steer + editable queue item.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.active_run = Some(provisional_run_summary(
                "run-rv-1".into(),
                created.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                2,
            ));
            v.thread.queued_turns = vec![queued.clone()];
            v.begin_edit_queued_turn(queued.id.clone(), window, cx);
        });
        assert!(view.read(cx).is_run_active());
        assert_eq!(
            view.read(cx).editing_queue_id.as_deref(),
            Some(queued.id.as_str())
        );
        redraw(window, cx);
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value("updated queued prompt", window, cx));
            v.save_edited_queued_turn(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            view.read(cx).thread.queued_turns.first().is_some_and(|q| {
                q.parts.iter().any(
                    |p| matches!(p, HubPart::Text { text, .. } if text == "updated queued prompt"),
                )
            })
        })
    });
    assert!(visual.read(|cx| view.read(cx).editing_queue_id.is_none()));

    rt.shutdown_blocking();
}

/// Turn folding and failed-tool expansion in the view, and deny-with-feedback on the approval card.
#[gpui_kit::test]
fn chat_turn_fold_explore_merge_failure_auto_expand_and_deny_with_feedback(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::model::agent::{
        AgentMessage, AgentRole, ApprovalDecision, ApprovalScope, ToolCallStatus,
    };
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::state::TranscriptDensity as Density;
    use spanbay_desktop::state::{LiveToolMeta, ThreadTurnEntry, TurnActivityItem};

    use crate::views::chat::ChatView;
    use crate::views::chat::thread::is_turn_collapsed;
    use crate::views::chat::trace::is_tool_call_expanded;

    let rt = open_runtime(cx);
    bind_default_shortcuts(cx);

    let (view, visual) = cx.add_window_view(ChatView::new);
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            let chat = view.read(cx);
            chat.catalog_and_board_idle() && chat.pending_task_count() == 0
        })
    });
    let session = seed_chat_session(&rt, None, None, None);
    let sid = session.id.clone();

    let mk_msg = |id: &str, seq: i64, role: AgentRole, parts: Vec<HubPart>| AgentMessage {
        id: id.to_owned(),
        session_id: sid.clone(),
        run_id: Some("r-w1".to_owned()),
        seq,
        role,
        parts,
        attachments: Vec::new(),
        model: Some("deepseek/deepseek-v4-pro".to_owned()),
        usage: None,
        partial: false,
        cost_micro_usd: 0,
        cost_currency: Some("USD".to_owned()),
        meta: Default::default(),
        error: None,
        created_at_ms: seq * 1_000,
    };

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = sid.clone();
            v.session = Some(session.clone());
            // Turn 1 (older finished turn): 2 consecutive read-only calls + 1 todo_write + answer.
            // Turn 2 (latest turn): 1 successful shell + 1 failed shell (exit 101) + answer.
            v.thread.messages = vec![
                mk_msg(
                    "u-1",
                    1,
                    AgentRole::User,
                    vec![HubPart::text("Explore repo")],
                ),
                mk_msg(
                    "a-1",
                    2,
                    AgentRole::Assistant,
                    vec![
                        HubPart::ToolCall {
                            id: "c-todo-1".to_owned(),
                            name: "todo_write".to_owned(),
                            arguments:
                                r#"{"todos":[{"id":"1","content":"Read","status":"completed"}]}"#
                                    .to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "c-read-1".to_owned(),
                            name: "read_file".to_owned(),
                            arguments: r#"{"path":"src/router.rs"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "c-read-1-dup".to_owned(),
                            name: "read_file".to_owned(),
                            arguments: r#"{"path":"src/router.rs"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "c-read-2".to_owned(),
                            name: "read_file".to_owned(),
                            arguments: r#"{"path":"src/limits.rs"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "c-grep-1".to_owned(),
                            name: "grep".to_owned(),
                            arguments: r#"{"pattern":"429"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::text("Explored router.rs."),
                    ],
                ),
                mk_msg(
                    "t-1",
                    3,
                    AgentRole::Tool,
                    vec![
                        HubPart::ToolResult {
                            call_id: "c-todo-1".to_owned(),
                            name: Some("todo_write".to_owned()),
                            content: vec![HubPart::text("ok")],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "c-read-1".to_owned(),
                            name: Some("read_file".to_owned()),
                            content: vec![HubPart::text("1\tfn router() {}")],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "c-read-1-dup".to_owned(),
                            name: Some("read_file".to_owned()),
                            content: vec![HubPart::text("1\tfn router() {}")],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "c-read-2".to_owned(),
                            name: Some("read_file".to_owned()),
                            content: vec![HubPart::text("1\tconst MAX: u32 = 15;")],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "c-grep-1".to_owned(),
                            name: Some("grep".to_owned()),
                            content: vec![HubPart::text("src/router.rs:1: 429")],
                            is_error: false,
                        },
                    ],
                ),
                mk_msg("u-2", 4, AgentRole::User, vec![HubPart::text("Run tests")]),
                mk_msg(
                    "a-2",
                    5,
                    AgentRole::Assistant,
                    vec![
                        HubPart::ToolCall {
                            id: "c-sh-ok".to_owned(),
                            name: "shell".to_owned(),
                            arguments: r#"{"command":"cargo test router"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "c-sh-fail".to_owned(),
                            name: "shell".to_owned(),
                            arguments: r#"{"command":"cargo build --offline"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::text("Offline build failed."),
                    ],
                ),
                mk_msg(
                    "t-2",
                    6,
                    AgentRole::Tool,
                    vec![
                        HubPart::ToolResult {
                            call_id: "c-sh-ok".to_owned(),
                            name: Some("shell".to_owned()),
                            content: vec![HubPart::text("test result: ok.")],
                            is_error: false,
                        },
                        HubPart::ToolResult {
                            call_id: "c-sh-fail".to_owned(),
                            name: Some("shell".to_owned()),
                            content: vec![HubPart::text("error: offline")],
                            is_error: true,
                        },
                    ],
                ),
            ];
            v.thread.live_tool_meta.insert(
                "c-sh-ok".to_owned(),
                LiveToolMeta {
                    status: ToolCallStatus::Ok,
                    duration_ms: 800,
                    exit_code: Some(0),
                    link: None,
                },
            );
            v.thread.live_tool_meta.insert(
                "c-sh-fail".to_owned(),
                LiveToolMeta {
                    status: ToolCallStatus::Error,
                    duration_ms: 3400,
                    exit_code: Some(101),
                    link: None,
                },
            );
            v.turn_inputs_version += 1;
            cx.notify();
        });
        redraw(window, cx);

        let entries = view.read(cx).cached_turn_entries();
        let ThreadTurnEntry::AssistantTurn(turn1) = &entries[1] else {
            panic!("expected AssistantTurn 1");
        };
        assert!(is_turn_collapsed(view.read(cx), turn1));

        // Toggle Turn 1 expanded -> collapsed.
        let t1_id = turn1.turn_id.clone();
        view.update(cx, |v, cx| v.toggle_turn_fold(t1_id.clone(), cx));
        assert!(!is_turn_collapsed(view.read(cx), turn1));
        redraw(window, cx);
        view.update(cx, |v, cx| v.toggle_turn_fold(t1_id, cx));
        assert!(is_turn_collapsed(view.read(cx), turn1));

        // Verify Turn 2 (failure auto-expand): exit 0 shell is collapsed, exit 101 shell is auto-expanded,
        // and even in Compact density mode a turn with a failure does not auto-collapse.
        view.update(cx, |v, cx| v.set_density(Density::Compact, cx));
        let entries_compact = view.read(cx).cached_turn_entries();
        let ThreadTurnEntry::AssistantTurn(turn2) = &entries_compact[3] else {
            panic!("expected AssistantTurn 2");
        };
        assert!(!is_turn_collapsed(view.read(cx), turn2));
        match (&turn2.spine[0], &turn2.spine[1]) {
            (TurnActivityItem::ToolCall(sh_ok), TurnActivityItem::ToolCall(sh_fail)) => {
                assert!(!is_tool_call_expanded(view.read(cx), sh_ok));
                assert!(is_tool_call_expanded(view.read(cx), sh_fail));
            }
            other => panic!("expected two shell ToolCalls, got {other:?}"),
        }
    });

    // 4. Deny with feedback: Tab on focused approval card opens deny_reason_input, typing
    //    feedback and submitting records ApprovalDecision::Deny with the feedback message.
    let (_ticket, card) = register_shell_approval(
        &rt,
        &sid,
        "r-deny-fb",
        "call-deny-fb",
        Some("cargo test *"),
        vec![ApprovalScope::Once, ApprovalScope::Session],
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.pending_approvals = vec![card];
            window.focus(&v.approval_focus, cx);
            cx.notify();
        });
        window.refresh();
    });
    visual.simulate_keystrokes("tab");
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert_eq!(
            view.read(cx).active_deny_reason_call(),
            Some("call-deny-fb"),
            "Tab on approval card must open the deny feedback input"
        );
        view.update(cx, |v, cx| {
            v.set_deny_reason_text("Only run router unit tests first", window, cx);
            v.submit_deny(cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| view.read(cx).last_approval_notice.is_some())
    });
    visual.read(|cx| {
        let notice = view
            .read(cx)
            .last_approval_notice
            .as_ref()
            .expect("deny-with-feedback notice recorded");
        assert_eq!(notice.decision, ApprovalDecision::Deny);
        assert_eq!(
            notice.reason.as_deref(),
            Some("Only run router unit tests first")
        );
    });

    rt.shutdown_blocking();
}

/// A chat waiting for approval stays in the chat list's Needs you group even when the loaded
/// page does not contain it, appears once, and opens on click.
#[gpui_kit::test]
fn chat_needs_you_lists_waiting_chats_outside_the_loaded_page(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::agent::dto::{
        AgentBoard, AgentBoardRow, BoardLimits, BoardWait, TokensToday,
    };
    use spanbay_desktop::core::model::agent::{
        AgentRunKind, AgentRunStatus, AgentRunSummary, AgentSessionSummary,
    };
    use spanbay_desktop::core::model::hub::HubUsage;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);

    let waiting_row = |run_id: &str, session_id: &str| AgentBoardRow {
        run: AgentRunSummary {
            run_id: run_id.to_owned(),
            session_id: session_id.to_owned(),
            kind: AgentRunKind::Main,
            parent_run_id: None,
            parent_call_id: None,
            status: AgentRunStatus::WaitingApproval,
            model_label: "deepseek/reasoner".to_owned(),
            target: None,
            iterations: 1,
            usage: HubUsage::default(),
            cost_micro_usd: 0,
            started_at_ms: 1_000,
            finished_at_ms: None,
            last_event_ms: Some(1_000),
            last_step: None,
            stop_reason: None,
            error_kind: None,
            error: None,
            last_seq: 0,
            role: None,
            status_detail: None,
            resume: None,
            cost_currency: None,
            failure: None,
            cap_inapplicable: None,
        },
        title: "Waiting elsewhere".to_owned(),
        folder: None,
        awake_ms: 0,
        waiting_for_slot: false,
        wait: Some(BoardWait::Approval),
        pending_approval: None,
        plan_done: 0,
        plan_total: 0,
        cost_currency: None,
        subagents: 0,
        subagent_counts: Default::default(),
        pending_changes: Default::default(),
        last_answer: None,
        approval_timed_out: false,
        seen: true,
        review: false,
    };
    let page = AgentSessionSummary {
        id: "s-page".to_owned(),
        title: "Loaded chat".to_owned(),
        target: None,
        message_count: 0,
        preview: String::new(),
        updated_at_ms: 1_000,
        pinned: false,
        archived: false,
        workspace_dir: None,
        parent_session_id: None,
        running: false,
        spanbay_workspace_id: None,
        spanbay_workspace_name: None,
        pending_added: 0,
        pending_removed: 0,
    };
    let board = AgentBoard {
        running: Vec::new(),
        // Two waiting runs of the same off-page chat must give one row.
        needs_you: vec![waiting_row("r-1", "s-wait"), waiting_row("r-2", "s-wait")],
        done: Vec::new(),
        limits: BoardLimits {
            max_concurrent_runs: 1,
            max_subagents: 1,
            max_steps: 1,
            approval_timeout_s: 1,
        },
        cost_today: Vec::new(),
        tokens_today: TokensToday::default(),
        running_processes: 0,
        active_subagents: 0,
    };
    // The real session list and board load in the background; inject only once both have
    // landed and retry if a late load (e.g. the attention snapshot) still replaces the data.
    expect_soon(visual, |visual| {
        if !visual.read(|cx| view.read(cx).catalog_and_board_idle()) {
            return false;
        }
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.sessions = vec![page.clone()];
                v.board = Some(board.clone());
                cx.notify();
            });
        });
        visual.run_until_parked();
        visual.read(|cx| {
            let v = view.read(cx);
            v.sessions.len() == 1 && v.board.as_ref() == Some(&board) && v.catalog_and_board_idle()
        })
    });
    visual.update(|window, cx| {
        redraw(window, cx);
        let flags = crate::views::chat::sidebar_board::needs_you_flags(view.read(cx));
        let off_page: Vec<&str> = flags
            .off_page
            .iter()
            .map(|r| r.run.session_id.as_str())
            .collect();
        assert_eq!(off_page, ["s-wait"]);
    });
    let at = test_bounds(visual, "chat-s-s-wait")
        .expect("off-page waiting chat is drawn in Needs you")
        .center();
    visual.simulate_click(at, Modifiers::none());
    visual.update(|_, cx| {
        assert_eq!(view.read(cx).thread.session_id, "s-wait");
    });

    rt.shutdown_blocking();
}

fn mk_interrupted_run(
    run_id: &str,
    session_id: &str,
    kind: spanbay_desktop::core::model::agent::AgentRunKind,
    started_at_ms: i64,
) -> spanbay_desktop::core::model::agent::AgentRunSummary {
    use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentRunSummary};
    use spanbay_desktop::core::model::hub::HubUsage;
    AgentRunSummary {
        run_id: run_id.to_owned(),
        session_id: session_id.to_owned(),
        kind,
        parent_run_id: None,
        parent_call_id: None,
        status: AgentRunStatus::Interrupted,
        model_label: "deepseek/reasoner".to_owned(),
        target: None,
        iterations: 1,
        usage: HubUsage::default(),
        cost_micro_usd: 0,
        started_at_ms,
        finished_at_ms: Some(started_at_ms + 1_000),
        last_event_ms: Some(started_at_ms + 1_000),
        last_step: None,
        stop_reason: None,
        error_kind: None,
        error: None,
        last_seq: 0,
        role: None,
        status_detail: None,
        resume: None,
        cost_currency: None,
        failure: None,
        cap_inapplicable: None,
    }
}

/// Opening an interrupted chat loads its resumable run (not shadowed by a newer board background
/// root) and restored gates from a real snapshot; clicking "Don't continue" removes the dock rows
/// and surfaces the released steer in the refreshed queue.
#[gpui_kit::test]
fn chat_dock_offers_resuming_an_interrupted_run_and_lists_its_kept_gates(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::model::agent::resume::{
        PendingGate, PendingGateKind, PendingGateStatus, ResumeState,
    };
    use spanbay_desktop::core::model::agent::{AgentRunKind, QueuedContent};
    use spanbay_desktop::core::model::hub::{HubPart, text_of};
    use spanbay_desktop::core::store::agent;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    let session = seed_chat_session(&rt, Some("Interrupted"), None, None);
    let run = mk_interrupted_run("r-int", &session.id, AgentRunKind::Main, 1_000);
    let bg_root = mk_interrupted_run("r-bg", &session.id, AgentRunKind::Background, 2_000);
    let gate = PendingGate {
        run_id: "r-int".to_owned(),
        gate_id: "call-w".to_owned(),
        session_id: session.id.clone(),
        call_id: Some("call-w".to_owned()),
        kind: PendingGateKind::Approval,
        payload: serde_json::json!({}),
        card_digest: String::new(),
        status: PendingGateStatus::Open,
        answer: None,
        opened_ms: 1_500,
        answered_ms: None,
    };
    rt.state()
        .db()
        .write(|tx| {
            agent::insert_agent_run(tx, &run)?;
            agent::insert_agent_run(tx, &bg_root)?;
            agent::switch_resume_state(
                tx,
                "r-int",
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::push_steer(
                tx,
                "r-int",
                &session.id,
                &QueuedContent::from(vec![HubPart::text("steer after crash")]),
            )?;
            agent::open_pending_gate(tx, &gate)
        })
        .expect("seed interrupted run");
    rt.state()
        .agent
        .refresh_restored_gates(&rt.state().db().conn().unwrap());

    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(session.id.clone(), cx));
    });
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        test_bounds(visual, "kept-r-int-call-w").is_some()
            && test_bounds(visual, "chat-resume-continue").is_some()
            && test_bounds(visual, "chat-resume-dismiss").is_some()
    });

    let at = test_bounds(visual, "chat-resume-dismiss")
        .expect("Don't continue is drawn")
        .center();
    visual.simulate_click(at, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let dismissed = agent::get_agent_run(&conn, "r-int")
            .unwrap()
            .and_then(|r| r.resume)
            .is_some_and(|r| r.state == ResumeState::Dismissed);
        let gate_gone = agent::get_pending_gate(&conn, "r-int", "call-w")
            .unwrap()
            .is_none();
        let rows_gone = test_bounds(visual, "chat-resume-dismiss").is_none()
            && test_bounds(visual, "chat-resume-continue").is_none()
            && test_bounds(visual, "kept-r-int-call-w").is_none();
        let steer_queued = test_bounds(visual, "chat-queued-bar").is_some()
            && visual.read(|cx| {
                view.read(cx)
                    .thread
                    .queued_turns
                    .iter()
                    .any(|turn| text_of(&turn.parts) == "steer after crash")
            });
        dismissed && gate_gone && rows_gone && steer_queued
    });

    rt.shutdown_blocking();
}

/// Builds a fresh child session linked to `parent` for a first-time `INSERT` (since
/// `save_agent_session` keeps `parent_session_id` immutable on update).
fn mk_child_session(
    parent: &spanbay_desktop::core::model::agent::AgentSession,
    id: &str,
    title: &str,
) -> spanbay_desktop::core::model::agent::AgentSession {
    let mut child = parent.clone();
    child.id = id.to_owned();
    child.title = title.to_owned();
    child.parent_session_id = Some(parent.id.clone());
    child.parent_run_id = None;
    child.last_message_id = None;
    child
}

/// Sub-agent child chats never render standalone Continue / Don't continue controls because their
/// runs resume through their parent run or board.
#[gpui_kit::test]
fn chat_dock_hides_standalone_resume_in_subagent_child_chat(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::agent::AgentRunKind;
    use spanbay_desktop::core::model::agent::resume::ResumeState;
    use spanbay_desktop::core::store::agent;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    let parent = seed_chat_session(&rt, Some("Parent"), None, None);
    let child = mk_child_session(&parent, "s-sub-hide", "Subagent");
    let sub_run = mk_interrupted_run("r-sub", &child.id, AgentRunKind::Subagent, 1_000);
    rt.state()
        .db()
        .write(|tx| {
            agent::save_agent_session(tx, &child)?;
            agent::insert_agent_run(tx, &sub_run)?;
            agent::switch_resume_state(tx, "r-sub", ResumeState::None, ResumeState::Resumable, None)
        })
        .expect("seed child session");

    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(child.id.clone(), cx));
    });
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        visual.read(|cx| {
            let v = view.read(cx);
            v.session.as_ref().is_some_and(|s| s.id == child.id)
                && v.thread
                    .active_run
                    .as_ref()
                    .is_some_and(|r| r.run_id == "r-sub")
        })
    });
    assert!(test_bounds(visual, "chat-resume-continue").is_none());
    assert!(test_bounds(visual, "chat-resume-dismiss").is_none());

    rt.shutdown_blocking();
}

/// Restored approval and question gates belonging to a hidden `task` child chat surface in the
/// parent chat's dock and can be answered there without navigating into the child chat.
#[gpui_kit::test]
fn chat_dock_surfaces_and_answers_restored_child_gates_in_parent_chat(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::app::RestoredAnswer;
    use spanbay_desktop::core::model::agent::resume::{
        PendingGate, PendingGateKind, PendingGateStatus, ResumeState,
    };
    use spanbay_desktop::core::model::agent::{
        AgentRunKind, ApprovalDecision, HumanGateBody, HumanGateDto, HumanGateKind, QuestionOption,
    };
    use spanbay_desktop::core::store::agent;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    let parent = seed_chat_session(&rt, Some("Parent"), None, None);
    let child = mk_child_session(&parent, "s-sub-gates", "Subagent");

    let parent_run = mk_interrupted_run("r-parent", &parent.id, AgentRunKind::Main, 1_000);

    let mut sub_run = mk_interrupted_run("r-sub", &child.id, AgentRunKind::Subagent, 1_500);
    sub_run.parent_run_id = Some("r-parent".to_owned());
    sub_run.parent_call_id = Some("call-task".to_owned());

    let q_dto = HumanGateDto {
        id: "sub-q".to_owned(),
        run_id: "r-sub".to_owned(),
        call_id: "sub-q".to_owned(),
        kind: HumanGateKind::Question,
        created_at_ms: 1_700,
        body: HumanGateBody::Question {
            question: "Which target?".to_owned(),
            options: vec![
                QuestionOption {
                    label: "Debug".to_owned(),
                    detail: None,
                },
                QuestionOption {
                    label: "Release".to_owned(),
                    detail: None,
                },
            ],
            multi: false,
            board: None,
        },
    };
    rt.state()
        .db()
        .write(|tx| {
            agent::save_agent_session(tx, &child)?;
            agent::insert_agent_run(tx, &parent_run)?;
            agent::insert_agent_run(tx, &sub_run)?;
            agent::switch_resume_state(
                tx,
                "r-parent",
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::switch_resume_state(
                tx,
                "r-sub",
                ResumeState::None,
                ResumeState::Resumable,
                None,
            )?;
            agent::open_pending_gate(
                tx,
                &PendingGate {
                    run_id: "r-sub".to_owned(),
                    gate_id: "sub-appr".to_owned(),
                    session_id: child.id.clone(),
                    call_id: Some("sub-appr".to_owned()),
                    kind: PendingGateKind::Approval,
                    payload: serde_json::json!({}),
                    card_digest: String::new(),
                    status: PendingGateStatus::Open,
                    answer: None,
                    opened_ms: 1_600,
                    answered_ms: None,
                },
            )?;
            agent::open_pending_gate(
                tx,
                &PendingGate {
                    run_id: "r-sub".to_owned(),
                    gate_id: "sub-q".to_owned(),
                    session_id: child.id.clone(),
                    call_id: Some("sub-q".to_owned()),
                    kind: PendingGateKind::Question,
                    payload: serde_json::to_value(&q_dto).unwrap(),
                    card_digest: String::new(),
                    status: PendingGateStatus::Open,
                    answer: None,
                    opened_ms: 1_700,
                    answered_ms: None,
                },
            )
        })
        .expect("seed parent and child gates");
    rt.state()
        .agent
        .refresh_restored_gates(&rt.state().db().conn().unwrap());

    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(parent.id.clone(), cx));
    });
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        test_bounds(visual, "kept-r-sub-sub-appr-allow").is_some()
            && test_bounds(visual, "kept-r-sub-sub-q-q1").is_some()
            && test_bounds(visual, "kept-r-sub-sub-q-submit").is_some()
    });

    // Answer the child's restored approval gate from the parent chat.
    let allow_pt = test_bounds(visual, "kept-r-sub-sub-appr-allow")
        .expect("child Allow once drawn in parent dock")
        .center();
    visual.simulate_click(allow_pt, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let Some(stored) = agent::get_pending_gate(&conn, "r-sub", "sub-appr").unwrap() else {
            return false;
        };
        let parsed = stored
            .answer
            .and_then(|v| serde_json::from_value::<RestoredAnswer>(v).ok());
        stored.status == PendingGateStatus::Answered
            && matches!(
                parsed,
                Some(RestoredAnswer::Approval(a)) if a.decision == ApprovalDecision::Allow
            )
            && test_bounds(visual, "kept-r-sub-sub-appr").is_none()
    });

    // Answer the child's restored question gate from the parent chat.
    let q1_pt = test_bounds(visual, "kept-r-sub-sub-q-q1")
        .expect("child option 1 drawn in parent dock")
        .center();
    visual.simulate_click(q1_pt, Modifiers::none());
    visual.run_until_parked();
    visual.update(redraw);
    let sub_pt = test_bounds(visual, "kept-r-sub-sub-q-submit")
        .expect("child Submit drawn in parent dock")
        .center();
    visual.simulate_click(sub_pt, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let Some(stored) = agent::get_pending_gate(&conn, "r-sub", "sub-q").unwrap() else {
            return false;
        };
        let parsed = stored
            .answer
            .and_then(|v| serde_json::from_value::<RestoredAnswer>(v).ok());
        stored.status == PendingGateStatus::Answered
            && matches!(
                parsed,
                Some(RestoredAnswer::Question(ans)) if ans.choices == vec![1]
            )
            && test_bounds(visual, "kept-r-sub-sub-q").is_none()
    });

    rt.shutdown_blocking();
}

/// Restored board checkpoint gates render working Confirm / Reject controls directly in the dock
/// (even though restart moved the task back to `pending`) and disappear once answered.
#[gpui_kit::test]
fn chat_dock_confirms_restored_board_gate_and_clears_row(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::model::agent::board::{
        BoardCaps, BoardDraft, BoardOrigin, BoardStageDraft, BoardTaskDraft, BoardTaskStatus,
    };
    use spanbay_desktop::core::model::agent::resume::{
        PendingGate, PendingGateKind, PendingGateStatus,
    };
    use spanbay_desktop::core::model::agent::roles::NodeFunction;
    use spanbay_desktop::core::model::agent::{AgentRunKind, TaskNodeKind};
    use spanbay_desktop::core::store::agent;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    let session = seed_chat_session(&rt, Some("Board"), None, None);
    let draft = BoardDraft {
        title: "Board".to_owned(),
        goal: String::new(),
        origin: BoardOrigin::Auto,
        stages: vec![BoardStageDraft {
            title: "Check".to_owned(),
            tasks: vec![BoardTaskDraft {
                key: "gate1".to_owned(),
                title: "Confirm split".to_owned(),
                brief: String::new(),
                function: NodeFunction::Reviewer,
                model_role: None,
                kind: Some(TaskNodeKind::Gate),
                depends_on: Vec::new(),
                writes: Vec::new(),
            }],
        }],
    };
    let root = mk_interrupted_run("r-root", &session.id, AgentRunKind::Background, 1_000);
    let tid = rt
        .state()
        .db()
        .write(|tx| {
            let board = agent::replace_board(
                tx,
                &session.id,
                &draft,
                BoardCaps {
                    stages: 10,
                    nodes: 50,
                },
                1,
            )?;
            let tid = board.stages[0].tasks[0].id.clone();
            agent::insert_agent_run(tx, &root)?;
            agent::open_pending_gate(
                tx,
                &PendingGate {
                    run_id: "r-root".to_owned(),
                    gate_id: tid.clone(),
                    session_id: session.id.clone(),
                    call_id: None,
                    kind: PendingGateKind::BoardNode,
                    payload: serde_json::json!({}),
                    card_digest: String::new(),
                    status: PendingGateStatus::Open,
                    answer: None,
                    opened_ms: 1_500,
                    answered_ms: None,
                },
            )?;
            Ok::<_, spanbay_desktop::core::store::StorageError>(tid)
        })
        .expect("seed board gate");
    rt.state()
        .agent
        .refresh_restored_gates(&rt.state().db().conn().unwrap());

    let row_key = format!("kept-r-root-{tid}");
    let confirm_key = format!("kept-r-root-{tid}-confirm");
    let reject_key = format!("kept-r-root-{tid}-reject");
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(session.id.clone(), cx));
    });
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        test_bounds(visual, &confirm_key).is_some() && test_bounds(visual, &reject_key).is_some()
    });

    let at = test_bounds(visual, &confirm_key)
        .expect("Confirm button drawn")
        .center();
    visual.simulate_click(at, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let done = agent::board_task_status(&conn, &tid).unwrap() == Some(BoardTaskStatus::Done);
        let gate_gone = agent::get_pending_gate(&conn, "r-root", &tid)
            .unwrap()
            .is_none();
        done && gate_gone && test_bounds(visual, &row_key).is_none()
    });

    rt.shutdown_blocking();
}

/// Restored multi-choice questions submit all selected chips plus optional free text, and restored
/// plans validate empty revisions and bind Reject directly to `(run_id, gate_id)`.
#[gpui_kit::test]
fn chat_dock_submits_restored_multi_question_and_rejects_restored_plan(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use spanbay_desktop::core::app::RestoredAnswer;
    use spanbay_desktop::core::model::agent::resume::{
        PendingGate, PendingGateKind, PendingGateStatus, ResumeState,
    };
    use spanbay_desktop::core::model::agent::{
        AgentRunKind, HumanGateBody, HumanGateDto, HumanGateKind, QuestionOption,
    };
    use spanbay_desktop::core::store::agent;

    use crate::ui::Tone;
    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);

    // Part A: restored multi-select question + optional free text.
    let sess_q = seed_chat_session(&rt, Some("Question"), None, None);
    let run_q = mk_interrupted_run("r-q", &sess_q.id, AgentRunKind::Main, 1_000);
    let q_dto = HumanGateDto {
        id: "q1".to_owned(),
        run_id: "r-q".to_owned(),
        call_id: "q1".to_owned(),
        kind: HumanGateKind::Question,
        created_at_ms: 1_500,
        body: HumanGateBody::Question {
            question: "Pick checks".to_owned(),
            options: vec![
                QuestionOption {
                    label: "Unit tests".to_owned(),
                    detail: None,
                },
                QuestionOption {
                    label: "Smoke".to_owned(),
                    detail: None,
                },
            ],
            multi: true,
            board: None,
        },
    };
    rt.state()
        .db()
        .write(|tx| {
            agent::insert_agent_run(tx, &run_q)?;
            agent::switch_resume_state(tx, "r-q", ResumeState::None, ResumeState::Resumable, None)?;
            agent::open_pending_gate(
                tx,
                &PendingGate {
                    run_id: "r-q".to_owned(),
                    gate_id: "q1".to_owned(),
                    session_id: sess_q.id.clone(),
                    call_id: Some("q1".to_owned()),
                    kind: PendingGateKind::Question,
                    payload: serde_json::to_value(&q_dto).unwrap(),
                    card_digest: String::new(),
                    status: PendingGateStatus::Open,
                    answer: None,
                    opened_ms: 1_500,
                    answered_ms: None,
                },
            )
        })
        .expect("seed question gate");
    rt.state()
        .agent
        .refresh_restored_gates(&rt.state().db().conn().unwrap());

    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(sess_q.id.clone(), cx));
    });
    let q_key = ("r-q".to_owned(), "q1".to_owned());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        test_bounds(visual, "kept-r-q-q1-q1").is_some()
            && test_bounds(visual, "kept-r-q-q1-q2").is_some()
            && test_bounds(visual, "kept-r-q-q1-submit").is_some()
            && visual.read(|cx| view.read(cx).restored_gate_inputs.contains_key(&q_key))
    });
    for chip in ["kept-r-q-q1-q1", "kept-r-q-q1-q2"] {
        let pt = test_bounds(visual, chip).expect("chip drawn").center();
        visual.simulate_click(pt, Modifiers::none());
        visual.run_until_parked();
        visual.update(redraw);
    }
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(entry) = v.restored_gate_inputs.get(&q_key) {
                entry
                    .input
                    .update(cx, |inp, cx| inp.set_value("extra note", window, cx));
            }
        });
    });
    visual.run_until_parked();
    visual.update(redraw);
    let submit_pt = test_bounds(visual, "kept-r-q-q1-submit")
        .expect("Submit drawn")
        .center();
    visual.simulate_click(submit_pt, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let Some(stored) = agent::get_pending_gate(&conn, "r-q", "q1").unwrap() else {
            return false;
        };
        let parsed = stored
            .answer
            .and_then(|v| serde_json::from_value::<RestoredAnswer>(v).ok());
        let matched = matches!(
            parsed,
            Some(RestoredAnswer::Question(ans))
                if ans.choices == vec![1, 2]
                    && ans.other.as_deref() == Some("extra note")
                    && !ans.skipped
        );
        stored.status == PendingGateStatus::Answered
            && matched
            && test_bounds(visual, "kept-r-q-q1").is_none()
    });

    // Part B: restored plan gate — empty revise warns, Reject binds to (run_id, gate_id),
    // dismisses the run, clears plan mode and removes the dock rows.
    let sess_p = seed_chat_session(&rt, Some("Plan"), None, None);
    let run_p = mk_interrupted_run("r-p", &sess_p.id, AgentRunKind::Main, 2_000);
    let p_dto = HumanGateDto {
        id: "p1".to_owned(),
        run_id: "r-p".to_owned(),
        call_id: "p1".to_owned(),
        kind: HumanGateKind::Plan,
        created_at_ms: 2_500,
        body: HumanGateBody::Plan {
            markdown: "1. Refactor router".to_owned(),
            title: Some("Router plan".to_owned()),
            steps: 1,
            board: None,
        },
    };
    rt.state()
        .db()
        .write(|tx| {
            agent::set_session_plan_mode(tx, &sess_p.id, true)?;
            agent::insert_agent_run(tx, &run_p)?;
            agent::switch_resume_state(tx, "r-p", ResumeState::None, ResumeState::Resumable, None)?;
            agent::open_pending_gate(
                tx,
                &PendingGate {
                    run_id: "r-p".to_owned(),
                    gate_id: "p1".to_owned(),
                    session_id: sess_p.id.clone(),
                    call_id: Some("p1".to_owned()),
                    kind: PendingGateKind::Plan,
                    payload: serde_json::to_value(&p_dto).unwrap(),
                    card_digest: String::new(),
                    status: PendingGateStatus::Open,
                    answer: None,
                    opened_ms: 2_500,
                    answered_ms: None,
                },
            )
        })
        .expect("seed plan gate");
    {
        let conn = rt.state().db().conn().unwrap();
        rt.state().agent.seed_plans(&conn);
        rt.state().agent.refresh_restored_gates(&conn);
    }

    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(sess_p.id.clone(), cx));
    });
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        test_bounds(visual, "kept-r-p-p1-plan-revise").is_some()
            && test_bounds(visual, "kept-r-p-p1-plan-reject").is_some()
            && test_bounds(visual, "kept-r-p-p1-plan-approve").is_some()
    });
    // Empty revision warns without closing the gate.
    let rev_pt = test_bounds(visual, "kept-r-p-p1-plan-revise")
        .expect("Revise drawn")
        .center();
    visual.simulate_click(rev_pt, Modifiers::none());
    visual.run_until_parked();
    visual.update(redraw);
    assert!(visual.read(|cx| { matches!(view.read(cx).status_msg, Some((Tone::Warning, _))) }));
    assert!(
        agent::get_pending_gate(&rt.state().db().conn().unwrap(), "r-p", "p1")
            .unwrap()
            .is_some()
    );

    let rej_pt = test_bounds(visual, "kept-r-p-p1-plan-reject")
        .expect("Reject drawn")
        .center();
    visual.simulate_click(rej_pt, Modifiers::none());
    expect_soon(visual, |visual| {
        visual.run_until_parked();
        visual.update(redraw);
        let conn = rt.state().db().conn().unwrap();
        let gate_gone = agent::get_pending_gate(&conn, "r-p", "p1")
            .unwrap()
            .is_none();
        let dismissed = agent::get_agent_run(&conn, "r-p")
            .unwrap()
            .and_then(|r| r.resume)
            .is_some_and(|r| r.state == ResumeState::Dismissed);
        let plan_off = visual.read(|cx| !view.read(cx).plan_mode);
        let rows_gone = test_bounds(visual, "kept-r-p-p1").is_none()
            && test_bounds(visual, "chat-resume-dismiss").is_none();
        gate_gone && dismissed && plan_off && rows_gone
    });

    rt.shutdown_blocking();
}

/// Current-turn review (`ReviewScope::Turn`) when the current turn made no file edits must show
/// zero files and never expose or revert earlier turns' file edits until switched to `All`.
#[gpui_kit::test]
fn chat_current_turn_review_with_no_edits_ignores_earlier_turns(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::agent::{
        AgentRole, AgentRunStatus, FileChange, FileChangeKind, FileChangeStatus,
    };
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::state::provisional_run_summary;

    use crate::views::chat::{ChatView, ReviewScope};

    let rt = open_runtime(cx);
    let temp = tempfile::tempdir().expect("temp workspace");
    let ws_dir = std::fs::canonicalize(temp.path()).expect("canonicalize temp workspace");
    let file_path = ws_dir.join("router.rs");
    std::fs::write(&file_path, "fn route() { v2(); }\n").expect("write router.rs");

    let session = seed_chat_session(&rt, Some("Turn Review"), Some(&ws_dir), None);
    let fc_turn_1 = FileChange {
        id: "fc-turn-1".to_owned(),
        session_id: session.id.clone(),
        run_id: "run-turn-1".to_owned(),
        call_id: "call-1".to_owned(),
        path: "router.rs".to_owned(),
        folder: None,
        kind: FileChangeKind::Edit,
        status: FileChangeStatus::Pending,
        before_sha256: None,
        after_sha256: Some("sha-after".to_owned()),
        added: 1,
        removed: 1,
        created_at_ms: 1_000,
    };
    rt.state()
        .db()
        .write(|tx| spanbay_desktop::core::store::agent::insert_file_change(tx, &fc_turn_1))
        .expect("insert turn 1 file change");

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    // Seed turn 1 (with file edit `fc-turn-1`) followed by current turn 2 (`run-turn-2`, no edits).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.session_id = session.id.clone();
            v.session = Some(session.clone());
            v.persisted_changes = vec![fc_turn_1.clone()];
            v.thread.messages = vec![
                chat_msg(
                    "m-u1",
                    &session.id,
                    Some("run-turn-1"),
                    1,
                    AgentRole::User,
                    vec![HubPart::text("edit router")],
                ),
                chat_msg(
                    "m-a1",
                    &session.id,
                    Some("run-turn-1"),
                    2,
                    AgentRole::Assistant,
                    vec![HubPart::text("edited router.rs")],
                ),
                chat_msg(
                    "m-u2",
                    &session.id,
                    Some("run-turn-2"),
                    3,
                    AgentRole::User,
                    vec![HubPart::text("explain the change only")],
                ),
            ];
            v.latest_session_run_id = Some("run-turn-2".to_owned());
            v.thread.active_run = Some(provisional_run_summary(
                "run-turn-2".to_owned(),
                session.id.clone(),
                AgentRunStatus::Completed,
                None,
                None,
                4,
            ));
            v.turn_inputs_version += 1;
            v.open_review(None, cx);
        });
        redraw(window, cx);
    });

    visual.update(|window, cx| {
        let v = view.read(cx);
        assert_eq!(v.review_scope, ReviewScope::Turn);
        assert!(
            v.review_selected_path.is_none(),
            "current turn with no edits must not select an earlier turn's file"
        );
        assert!(
            v.review_diff_cache.is_none(),
            "current turn with no edits must not load an earlier turn's diff"
        );
        // Attempting to open undo precheck in current-turn scope with 0 edits is a no-op.
        view.update(cx, |v, cx| v.open_undo_precheck(cx));
        redraw(window, cx);
        assert!(
            !view.read(cx).review_undo_precheck,
            "open_undo_precheck must not arm precheck when current turn has no edits"
        );
    });
    assert!(test_bounds(visual, "chat-rv-keep-all").is_none());
    assert!(test_bounds(visual, "chat-rv-undo-all").is_none());
    assert!(test_bounds(visual, "chat-rv-file-0").is_none());

    // Switching to All scope reveals turn 1's file; switching back to Turn hides it again.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.set_review_scope(ReviewScope::All, cx));
        redraw(window, cx);
        assert_eq!(
            view.read(cx).review_selected_path.as_deref(),
            Some("router.rs")
        );
        view.update(cx, |v, cx| v.open_undo_precheck(cx));
        assert!(view.read(cx).review_undo_precheck);

        view.update(cx, |v, cx| v.set_review_scope(ReviewScope::Turn, cx));
        redraw(window, cx);
        assert!(!view.read(cx).review_undo_precheck);
    });
    assert!(test_bounds(visual, "chat-rv-file-0").is_none());
    assert_eq!(
        std::fs::read_to_string(&file_path).expect("read router.rs"),
        "fn route() { v2(); }\n"
    );

    // Also verify ChatView's mounted media_cache retains recently-visible images on eviction.
    visual.update(|_, cx| {
        view.update(cx, |v, _| {
            let mut cache = v.media_cache.borrow_mut();
            cache.clear();
            for i in 0..crate::views::chat::types::MAX_MEDIA_CACHE_ENTRIES {
                cache.insert(format!("att-thumb-{i}"), None);
            }
            let _ = cache.get("att-thumb-0");
            cache.insert("att-thumb-overflow".to_owned(), None);
            assert!(cache.contains_key("att-thumb-0"));
            assert!(!cache.contains_key("att-thumb-1"));
        });
    });

    rt.shutdown_blocking();
}
