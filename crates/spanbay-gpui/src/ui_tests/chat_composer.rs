//! The chat composer: triggers, chips, IME guards, the queue and turn edits.

use super::support::{wait_for_ticking as wait_for, *};

#[gpui_kit::test]
fn chat_composer_triggers_slash_at_chips_keys_and_contexts(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::dto::ContextRef;
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput, AgentSkill};
    use spanbay_desktop::state::TranscriptDensity;
    use spanbay_desktop::state::{TriggerKind, provisional_run_summary};

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);

    // Create a real workspace folder with a nested file for `@` search & folder drill-in.
    let temp = tempfile::tempdir().expect("temp workspace");
    let folder = temp.path();
    std::fs::create_dir_all(folder.join("src")).expect("create src dir");
    let router_body: String = (1..=30).map(|i| format!("// line {i}\n")).collect();
    std::fs::write(folder.join("src/router.rs"), router_body).expect("write router.rs");

    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Trigger Test Chat".into()),
            workspace_dir: Some(folder.to_string_lossy().into_owned()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");

    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.session.as_ref().is_some_and(|s| s.id == created.id) && v.workspace_info.is_some()
        }),
        "initial ChatView auto-open must settle before trigger assertions"
    );

    // Seed one enabled skill and focus the composer textarea.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.available_skills = vec![AgentSkill {
                name: "rust-review".into(),
                description: "Rust safety checklist".into(),
                path: "/tmp/rust-review".into(),
                origin: "managed".into(),
                enabled: true,
            }];
            v.composer.update(cx, |c, cx| c.focus(window, cx));
            cx.notify();
        });
        redraw(window, cx);
    });

    // 1. Typing `/` opens the trigger menu.
    visual.simulate_keystrokes("/");
    visual.update(|window, cx| {
        redraw(window, cx);
        let v = view.read(cx);
        assert!(v.triggers.is_open(), "typing `/` must open trigger popup");
        assert_eq!(
            v.triggers.active.as_ref().map(|a| a.kind),
            Some(TriggerKind::Slash)
        );
        assert!(
            v.triggers.flat_actions.len() >= 7,
            "expected 6 actions + 1 enabled skill"
        );
    });

    // 2. Typing `density` and pressing Enter runs the action, clears text, and does NOT send.
    visual.simulate_input("density");
    visual.update(|window, cx| {
        window.refresh();
        assert!(view.read(cx).triggers.is_open());
        assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
    });
    visual.simulate_keystrokes("enter");
    visual.update(|window, cx| {
        redraw(window, cx);
        let v = view.read(cx);
        assert!(!v.triggers.is_open(), "popup must close after action");
        assert_eq!(
            v.density,
            TranscriptDensity::Verbose,
            "Enter on /density must execute cycle_density"
        );
        assert_eq!(
            v.composer.read(cx).value().as_str(),
            "",
            "action execution must remove typed `/density`"
        );
        assert!(
            !v.is_submitting() && v.pending_user_text.is_none(),
            "Enter while popup is open must NOT send a chat message"
        );
    });

    // 3. Esc dismisses and does NOT reopen on caret movement until token is edited.
    visual.simulate_input("/plan");
    visual.update(|window, cx| {
        window.refresh();
        assert!(view.read(cx).triggers.is_open());
    });
    visual.simulate_keystrokes("escape");
    visual.update(|window, cx| {
        window.refresh();
        assert!(!view.read(cx).triggers.is_open(), "Esc must dismiss popup");
        assert!(view.read(cx).triggers.dismissed.is_some());
    });
    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("right");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !view.read(cx).triggers.is_open(),
            "dismissed token must stay closed until edited"
        );
        // Clear composer for next phase.
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("", window, cx);
                c.focus(window, cx);
            });
        });
        window.refresh();
    });

    // 4. `@` file search, folder Tab drill-in, file chip with line range, and Backspace atomic removal.
    visual.simulate_keystrokes("@");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.triggers.is_open()
                && !v.triggers.search_in_flight
                && !v.triggers.file_results.is_empty()
        }),
        "bound dir top-level search must return src/"
    );
    // Tab on `src/` folder drills in keeping popup open.
    visual.simulate_keystrokes("tab");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.triggers.is_open()
                && v.composer.read(cx).value().as_str() == "@src/"
                && v.triggers
                    .file_results
                    .iter()
                    .any(|r| r.path == "src/router.rs" && r.size.is_some_and(|s| s > 0))
        }),
        "Tab on src/ must drill into @src/ and list router.rs"
    );
    // Append `:10-20` and press Enter to insert an inline atomic file chip.
    visual.simulate_input("router.rs:10-20");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.triggers.is_open() && !v.triggers.search_in_flight && v.triggers.active_idx.is_some()
        }),
        "filtered @src/router.rs:10-20 must highlight router.rs"
    );
    visual.simulate_keystrokes("enter");
    visual.update(|window, cx| {
        redraw(window, cx);
        assert!(
            !view.read(cx).triggers.is_open(),
            "selecting file chip must close popup"
        );
        assert!(
            !view.read(cx).is_submitting() && view.read(cx).pending_user_text.is_none(),
            "Enter selecting file chip must NOT send"
        );
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
        let (_, _, contexts, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
        assert_eq!(
            contexts,
            vec![ContextRef::File {
                path: "src/router.rs".into(),
                line_start: Some(10),
                line_end: Some(20),
            }]
        );
    });

    // Backspace deletes trailing space, then removes the chip atomically.
    visual.simulate_keystrokes("backspace");
    visual.simulate_keystrokes("backspace");
    visual.update(|window, cx| {
        window.refresh();
        let v = view.read(cx);
        assert!(
            v.composer.read(cx).tokens().is_empty(),
            "Backspace must remove the inline chip atomically"
        );
        assert_eq!(v.composer.read(cx).value().as_str(), "");
    });

    // 5. Re-select file chip + skill chip, send through enqueue_turn, verify ContextRef::File persisted,
    //    and verify queued-turn edit backfill restores the inline tokens.
    visual.simulate_input("@src/router.rs:10-20");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.triggers.is_open() && !v.triggers.search_in_flight && v.triggers.active_idx.is_some()
        }),
        "file match must be ready before Enter"
    );
    visual.simulate_keystrokes("enter");
    visual.simulate_input("/rust");
    visual.update(|window, cx| {
        window.refresh();
        assert!(view.read(cx).triggers.is_open());
    });
    visual.simulate_keystrokes("enter");
    visual.simulate_input("check retry");

    visual.update(|window, cx| {
        window.refresh();
        view.update(cx, |v, cx| {
            // Mark run active so send_message routes through enqueue_turn and persists ContextRef in SQLite.
            v.thread.active_run = Some(provisional_run_summary(
                "run-trigger-1".into(),
                created.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                1,
            ));
            v.send_message(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).thread.queued_turns.is_empty()),
        "sending with file + skill chips while active must persist queued turn"
    );
    visual.update(|window, cx| {
        let q = view
            .read(cx)
            .thread
            .queued_turns
            .first()
            .expect("queued turn")
            .clone();
        assert_eq!(q.skills, vec!["rust-review".to_owned()]);
        let decoded: Vec<ContextRef> = q
            .contexts
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        assert_eq!(
            decoded,
            vec![ContextRef::File {
                path: "src/router.rs".into(),
                line_start: Some(10),
                line_end: Some(20),
            }],
            "queued turn must persist ContextRef::File with line range"
        );
        // Backfilling the queued turn for editing must restore both inline tokens.
        view.update(cx, |v, cx| {
            v.begin_edit_queued_turn(q.id.clone(), window, cx);
        });
        let (_, back_skills, back_contexts, _) =
            view.update(cx, |v, cx| v.extract_composer_payload(cx));
        assert_eq!(back_skills, vec!["rust-review".to_owned()]);
        assert_eq!(back_contexts, decoded);
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 2);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_trigger_popup_esc_closes_only_popup_not_outer_overlay(cx: &mut TestAppContext) {
    use crate::app::actions::bind_app_shortcuts;
    use crate::ui::WindowExt as _;
    use std::collections::BTreeMap;

    let rt = open_runtime(cx);

    cx.update(|cx| {
        // Bind real application shortcuts (`escape` -> global `CloseOverlay`).
        bind_app_shortcuts(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let chat = visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(NavModule::Chat, cx);
        });
        window.open_sheet(cx, |sheet, _, _| sheet.title("Test Sheet"));
        redraw(window, cx);
        assert!(
            window.has_active_sheet(cx),
            "outer sheet overlay must be open"
        );
        let chat = shell
            .read(cx)
            .modules
            .chat
            .clone()
            .expect("mounted ChatView");
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.focus(window, cx));
        });
        redraw(window, cx);
        chat
    });

    // Type `/` -> trigger popup opens while outer sheet is also open.
    visual.simulate_keystrokes("/");
    visual.update(|window, cx| {
        window.refresh();
        assert!(chat.read(cx).triggers.is_open());
        assert!(window.has_active_sheet(cx));
    });

    // First Esc: closes ONLY the trigger popup; outer sheet remains open.
    visual.simulate_keystrokes("escape");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !chat.read(cx).triggers.is_open(),
            "first Esc must dismiss trigger popup"
        );
        assert!(
            window.has_active_sheet(cx),
            "first Esc must NOT close outer sheet"
        );
    });

    // Second Esc: trigger popup is closed, so CloseOverlay reaches AppShell and closes sheet.
    visual.simulate_keystrokes("escape");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !window.has_active_sheet(cx),
            "second Esc must close outer sheet"
        );
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_queued_turn_request_chip_edit_roundtrip_warm_and_cold_cache(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::dto::ContextRef;
    use spanbay_desktop::core::app::{
        SaveRequestInput, agent_session_create_impl, request_save_impl,
    };
    use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput};
    use spanbay_desktop::core::model::ai_request::RequestMode;
    use spanbay_desktop::core::model::{
        AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody,
    };
    use spanbay_desktop::state::{ComposerChipMeta, provisional_run_summary};

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    workspace_create_impl(rt.state(), "ws-q-req".into(), "Queue Req WS".into())
        .expect("create workspace");
    request_save_impl(
        rt.state(),
        SaveRequestInput {
            id: "req-refunds-1".into(),
            workspace_id: "ws-q-req".into(),
            collection_id: None,
            folder_id: None,
            name: "/refunds".into(),
            protocol: ProtocolKind::HttpRest,
            method: HttpMethod::Post,
            url: "https://api.acme.dev/v1/refunds".into(),
            query_params: Vec::new(),
            path_variables: Vec::new(),
            headers: Vec::new(),
            auth: AuthConfig::None,
            body: RequestBody::None,
            network_options: NetworkOptions::default(),
            assertions: Vec::new(),
            description: String::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: 0,
            mode: RequestMode::Http,
            ai: None,
            examples: None,
        },
    )
    .expect("seed request");

    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Queue Request Chip Chat".into()),
            spanbay_workspace_id: Some("ws-q-req".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");

    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == created.id)
        }),
        "initial session must open"
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.focus(window, cx));
        });
        window.refresh();
    });

    // Select the Request chip via `@refunds` (no folder bound -> SpanBay objects only).
    visual.simulate_input("@refunds");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.triggers.is_open()
                && v.triggers.object_cache.is_some()
                && v.triggers.active_idx.is_some()
        }),
        "SpanBay request object must match @refunds"
    );
    visual.simulate_keystrokes("enter");
    visual.simulate_input("recheck 429");

    // Send while run active -> persists QueuedTurn with ContextRef::Request.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.active_run = Some(provisional_run_summary(
                "run-q-req-1".into(),
                created.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                1,
            ));
            v.send_message(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).thread.queued_turns.is_empty()),
        "queued turn with Request chip must persist"
    );

    let expected_ref = ContextRef::Request {
        workspace_id: "ws-q-req".into(),
        request_id: "req-refunds-1".into(),
    };

    // Warm-cache edit backfill: preserves POST /refunds chip with zero duplicate `@<id>` text.
    let q_id = visual.update(|window, cx| {
        let q = view.read(cx).thread.queued_turns[0].clone();
        view.update(cx, |v, cx| {
            v.begin_edit_queued_turn(q.id.clone(), window, cx);
        });
        let text = view.read(cx).composer.read(cx).value().to_string();
        assert_eq!(text, "@POST /refunds recheck 429");
        assert!(
            !text.contains("req-refunds-1"),
            "warm backfill must not leak raw request id"
        );
        let tokens = view.read(cx).composer.read(cx).tokens().to_vec();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].token().label().as_str(), "/refunds");
        let (_, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
        assert_eq!(ctxs, vec![expected_ref.clone()]);
        q.id
    });

    // Cold-cache edit backfill (simulates restart): repeated twice without edits, saved text
    // must remain byte-for-byte identical to the original user text with zero synthetic prefix.
    for round in 1..=2 {
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.triggers.object_cache = None;
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
            });
            let raw_val = view.read(cx).composer.read(cx).value().to_string();
            assert!(
                !raw_val.contains("req-refu"),
                "round {round}: cold-cache edit must not inject synthetic placeholder text: {raw_val:?}"
            );
            let tokens = view.read(cx).composer.read(cx).tokens().to_vec();
            assert_eq!(tokens.len(), 1);
            let meta = ComposerChipMeta::from_token_id(tokens[0].token().id())
                .expect("valid request chip meta");
            assert_eq!(meta.to_context_ref(), Some(expected_ref.clone()));
        });
        // Off-thread backfill upgrades the cold-cache chip label to the real request name.
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx)
                    .composer
                    .read(cx)
                    .tokens()
                    .first()
                    .is_some_and(|t| t.token().label().as_str() == "/refunds")
            }),
            "round {round}: cold-cache edit must hydrate request display label off-thread"
        );
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@POST /refunds recheck 429",
                "round {round}: hydrated cold-cache buffer must match original user text"
            );
            view.update(cx, |v, cx| v.save_edited_queued_turn(window, cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).editing_queue_id.is_none()),
            "round {round}: saving unchanged cold-edited queued turn must succeed"
        );
        visual.update(|_, cx| {
            let q = &view.read(cx).thread.queued_turns[0];
            let saved_text: String = q
                .parts
                .iter()
                .filter_map(|p| match p {
                    spanbay_desktop::core::model::hub::HubPart::Text { text, .. } => {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(
                saved_text, "@POST /refunds recheck 429",
                "round {round}: saved text must equal original user text exactly"
            );
            let decoded: Vec<ContextRef> = q
                .contexts
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect();
            assert_eq!(decoded, vec![expected_ref.clone()]);
        });
    }

    // Cold-cache edit with an explicit append (`" now"`): saves exact edited text + ContextRef.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.triggers.object_cache = None;
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx)
                .composer
                .read(cx)
                .tokens()
                .first()
                .is_some_and(|t| t.token().label().as_str() == "/refunds")
        }),
        "cold-cache edit must hydrate before appending"
    );
    visual.update(|window, cx| {
        window.refresh();
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.insert(" now", window, cx));
            v.save_edited_queued_turn(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx).editing_queue_id.is_none()
                && view.read(cx).thread.queued_turns.first().is_some_and(|q| {
                    q.parts.iter().any(|p| {
                        matches!(
                            p,
                            spanbay_desktop::core::model::hub::HubPart::Text { text, .. }
                                if text == "@POST /refunds recheck 429 now"
                        )
                    })
                })
        }),
        "edited queued turn must save exact text without synthetic placeholder"
    );
    visual.update(|_, cx| {
        let q = &view.read(cx).thread.queued_turns[0];
        let decoded: Vec<ContextRef> = q
            .contexts
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        assert_eq!(decoded, vec![expected_ref]);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_composer_rejects_context_chips_over_the_limit(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::MAX_CONTEXTS_PER_MESSAGE;
    use spanbay_desktop::state::ComposerChipMeta;

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    visual.update(|window, cx| {
        redraw(window, cx);
        // Guard against attaching a context chip past the limit.
        view.update(cx, |v, cx| {
            let mut text = String::new();
            let mut spans = Vec::new();
            for i in 0..MAX_CONTEXTS_PER_MESSAGE {
                let meta = ComposerChipMeta::File {
                    path: format!("src/f{i}.rs"),
                    line_start: None,
                    line_end: None,
                    bytes: Some(10),
                };
                let start = text.len();
                let raw = meta.raw_text();
                text.push_str(&raw);
                let end = text.len();
                text.push(' ');
                spans.push((start..end, meta));
            }
            let trigger_start = text.len();
            text.push_str("@extra");
            let trigger_end = text.len();
            let mut content = crate::ui::InputContent::new(text);
            for (range, meta) in spans {
                let tok = crate::ui::InlineToken::new(meta.to_token_id(), meta.raw_text())
                    .with_label(meta.base_label());
                content = content.with_token(range, tok).expect("valid token");
            }
            v.composer
                .update(cx, |c, cx| c.set_value(content, window, cx));
            v.triggers.active = Some(spanbay_desktop::state::ActiveTrigger {
                kind: spanbay_desktop::state::TriggerKind::At,
                query: "extra".into(),
                range: trigger_start..trigger_end,
            });
            v.triggers.flat_actions = vec![
                crate::views::chat::composer_triggers::TriggerRowAction::InsertChip(
                    ComposerChipMeta::File {
                        path: "src/f_overflow.rs".into(),
                        line_start: None,
                        line_end: None,
                        bytes: Some(10),
                    },
                ),
            ];
            v.apply_trigger_selection(0, false, window, cx);
        });
        assert_eq!(
            view.read(cx).composer.read(cx).tokens().len(),
            MAX_CONTEXTS_PER_MESSAGE,
            "21st context chip must be rejected"
        );
        assert!(
            view.read(cx).status_msg.is_some(),
            "exceeding MAX_CONTEXTS_PER_MESSAGE must surface a warning"
        );
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_failed_enqueue_queue_edit_and_gate_steer_restore_input_and_comments(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::agent::dto::ContextRef;
    use spanbay_desktop::core::app::{
        agent_attachment_put_bytes_impl, agent_queue_add_impl, agent_queue_remove_impl,
        agent_session_create_impl,
    };
    use spanbay_desktop::core::model::agent::{
        AgentRunStatus, AgentSessionInput, HumanGateBody, HumanGateDto, HumanGateKind,
        MAX_QUEUED_TURNS,
    };
    use spanbay_desktop::core::model::hub::{HubDocument, HubDocumentSource, HubPart};
    use spanbay_desktop::state::{ComposerChipMeta, provisional_run_summary};

    use crate::ui::InlineToken;
    use crate::views::chat::{ChatView, DiffCommentChip};

    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().expect("temp data dir");
    let rt = Arc::new(
        DesktopRuntime::open_at(&temp.path().join("spanbay.sqlite3")).expect("disk runtime"),
    );
    let settings = settings_get_impl(rt.state());
    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Lost Input Regression Chat".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");

    // Store a real attachment so queued-turn edit preserves non-text HubParts.
    let att =
        agent_attachment_put_bytes_impl(rt.state(), "spec.txt", "text/plain", b"hello spec", None)
            .expect("put attachment");

    // Seed 1 queued turn carrying a PDF/text attachment + History & Flow ContextRefs.
    let seed_contexts = vec![
        ContextRef::History {
            workspace_id: "ws-1".into(),
            history_id: "hist-999999".into(),
        },
        ContextRef::Flow {
            workspace_id: "ws-1".into(),
            flow_id: "flow-888888".into(),
        },
    ];
    let seed_parts = vec![
        HubPart::text("inspect flow"),
        HubPart::Document {
            document: HubDocument {
                media_type: att.media_type.clone(),
                name: Some(att.name.clone()),
                source: HubDocumentSource::AttachmentRef {
                    attachment_id: att.id.clone(),
                },
            },
        },
    ];
    let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
        rt.state(),
        &created.id,
        seed_parts,
        Vec::new(),
        &seed_contexts,
        spanbay_desktop::core::model::agent::board::BoardMode::Auto,
    ));
    // Fill the remaining queue slots so enqueueing another turn fails with queue-full.
    for i in 1..MAX_QUEUED_TURNS {
        let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text(format!("filler {i}"))],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ));
    }
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
    });

    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.session.as_ref().is_some_and(|s| s.id == created.id)
                && !v.thread.queued_turns.is_empty()
        }),
        "session and seeded queue must load"
    );

    // 1. Editing queued turn #0 on cold cache preserves History+Flow ContextRefs AND its attachment.
    let q0_id = visual.update(|window, cx| {
        let q0 = view.read(cx).thread.queued_turns[0].clone();
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q0.id.clone(), window, cx);
        });
        let (_, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
        assert_eq!(
            ctxs.len(),
            2,
            "cold-cache edit must rebuild both History and Flow chips"
        );
        q0.id
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx)
                .pending_attachments
                .iter()
                .any(|a| a.id == att.id)
        }),
        "queued turn edit must hydrate existing attachment chip"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.save_edited_queued_turn(window, cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).editing_queue_id.is_none()),
        "saving edited queued turn must succeed"
    );
    visual.update(|_, cx| {
        let q0 = &view.read(cx).thread.queued_turns[0];
        let has_doc = q0
            .parts
            .iter()
            .any(|p| matches!(p, HubPart::Document { .. }));
        assert!(
            has_doc,
            "saving edited queued turn must preserve existing attachment part"
        );
        let decoded: Vec<ContextRef> = q0
            .contexts
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        assert_eq!(
            decoded, seed_contexts,
            "saving edited queued turn must be lossless"
        );
    });

    // 2. Failed save-edit (item removed/already started running) restores draft + attachments.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.begin_edit_queued_turn(q0_id.clone(), window, cx)
        });
    });
    assert!(wait_for(visual, &|cx| !view
        .read(cx)
        .pending_attachments
        .is_empty()));
    let _ = agent_queue_remove_impl(rt.state(), &created.id, &q0_id);
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.status_msg = None;
            v.composer
                .update(cx, |c, cx| c.insert(" edited-text", window, cx));
            v.save_edited_queued_turn(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
        "failed queue update must surface error and restore draft backup"
    );
    visual.update(|window, cx| {
        redraw(window, cx);
        assert!(
            view.read(cx)
                .composer
                .read(cx)
                .value()
                .contains("edited-text"),
            "restored draft must retain user edits"
        );
        assert!(
            !view.read(cx).pending_attachments.is_empty(),
            "restored draft must retain attachments"
        );
    });

    // 3. Re-fill queue to max and verify enqueue failure restores text, tokens, attachments, and diff comments.
    let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
        rt.state(),
        &created.id,
        vec![HubPart::text("refill")],
        Vec::new(),
        &[],
        spanbay_desktop::core::model::agent::board::BoardMode::Auto,
    ));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.editing_queue_id = None;
            v.thread.active_run = Some(provisional_run_summary(
                "run-full-1".into(),
                created.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                1,
            ));
            let meta = ComposerChipMeta::File {
                path: "src/lib.rs".into(),
                line_start: None,
                line_end: None,
                bytes: Some(100),
            };
            let tok =
                InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
            let content = crate::ui::InputContent::new("@src/lib.rs keep me")
                .with_token(0..11, tok)
                .expect("token");
            v.composer
                .update(cx, |c, cx| c.set_value(content, window, cx));
            v.pending_attachments = vec![att.clone()];
            v.diff_comments = vec![DiffCommentChip {
                path: "src/lib.rs".into(),
                line: 12,
                comment: "do not lose".into(),
            }];
            v.status_msg = None;
            v.send_message(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
        "queue-full enqueue failure must restore composer backup"
    );
    visual.update(|window, cx| {
        redraw(window, cx);
        let v = view.read(cx);
        assert_eq!(v.composer.read(cx).value().as_str(), "@src/lib.rs keep me");
        assert_eq!(v.composer.read(cx).tokens().len(), 1);
        assert_eq!(v.pending_attachments.len(), 1);
        assert_eq!(v.diff_comments.len(), 1);
        assert_eq!(v.diff_comments[0].comment, "do not lose");
    });

    // 4. Open human gate: send_message routes to steer_active_run BEFORE draining diff_comments,
    //    and when steer returns Ok(false) (no live run handle) diff_comments are restored intact.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.thread.open_gates = vec![(
                "run-gate-1".into(),
                HumanGateDto {
                    id: "gate-1".into(),
                    run_id: "run-gate-1".into(),
                    call_id: "call-1".into(),
                    kind: HumanGateKind::Plan,
                    created_at_ms: 1_000,
                    body: HumanGateBody::Plan {
                        title: Some("Plan".into()),
                        markdown: "step 1".into(),
                        steps: 1,
                        board: None,
                    },
                },
            )];
            v.composer.update(cx, |c, cx| c.set_value("", window, cx));
            v.pending_attachments.clear();
            v.diff_comments = vec![DiffCommentChip {
                path: "src/main.rs".into(),
                line: 5,
                comment: "keep on gate steer".into(),
            }];
            v.send_message(window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).diff_comments.is_empty()),
        "gate-routed steer must receive and restore diff_comments on failure instead of losing them"
    );
    visual.update(|_, cx| {
        assert_eq!(view.read(cx).diff_comments[0].comment, "keep on gate steer");
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_composer_ime_guards_selection_slash_button_tab_and_category_back(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::AgentSessionInput;
    use spanbay_desktop::state::SpanBayObjectGroup;

    use crate::app::actions::bind_app_shortcuts;
    use crate::ui::WindowExt as _;
    use gpui_kit::EntityInputHandler as _;
    use std::collections::BTreeMap;

    let rt = open_runtime(cx);
    let temp = tempfile::tempdir().expect("temp workspace");
    let folder = temp.path();
    std::fs::create_dir_all(folder.join("My Docs")).expect("create dir with space");
    std::fs::write(folder.join("My Docs/notes.md"), "hello").expect("write notes.md");

    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("IME & Trigger Regression".into()),
            workspace_dir: Some(folder.to_string_lossy().into_owned()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");

    cx.update(|cx| {
        bind_app_shortcuts(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let chat = visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(NavModule::Chat, cx);
        });
        window.open_sheet(cx, |sheet, _, _| sheet.title("Test Sheet"));
        redraw(window, cx);
        shell
            .read(cx)
            .modules
            .chat
            .clone()
            .expect("mounted ChatView")
    });

    assert!(wait_for(visual, &|cx| {
        chat.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == created.id)
    }));

    // 1. IME composition: Enter must NOT send, Escape cancels IME without closing outer sheet,
    //    and clicking a popup row during composition is safely ignored.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.focus(window, cx);
                c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            });
        });
        redraw(window, cx);
        assert!(chat.update(cx, |v, cx| v.is_composer_composing(window, cx)));
    });
    visual.simulate_keystrokes("enter");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !chat.read(cx).is_submitting() && chat.read(cx).pending_user_text.is_none(),
            "Enter during IME composition must NOT send"
        );
        // Re-enter IME composition to test clicking a popup row and pressing Escape while composing.
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.focus(window, cx);
                c.replace_and_mark_text_in_range(None, "pinyin", None, window, cx);
            });
        });
        redraw(window, cx);
        assert!(
            window.has_active_sheet(cx),
            "sheet must still be open before escape"
        );
        assert!(
            chat.update(cx, |v, cx| v.is_composer_composing(window, cx)),
            "composer must be composing before escape"
        );
        // Clicking a popup row during IME composition must safely no-op without slicing mid-char.
        chat.update(cx, |v, cx| v.apply_trigger_selection(0, false, window, cx));
    });
    visual.simulate_keystrokes("escape");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !chat.update(cx, |v, cx| v.is_composer_composing(window, cx)),
            "Escape during IME composition must reach textarea and unmark composition"
        );
        assert!(
            window.has_active_sheet(cx),
            "Escape during IME composition must NOT close AppShell sheet overlay"
        );
        // Close sheet before testing trigger UI.
        window.close_sheet(cx);
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("", window, cx);
                c.focus(window, cx);
            });
        });
        window.refresh();
    });

    // 2. `/ Skills` button repeated clicks must NOT insert `/ / /`; works before space;
    //    Tab on `/` action must NOT execute it.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value(" foo", window, cx);
                c.set_selected_range_with_direction(0..0, false, cx);
            });
            v.insert_slash_from_button(window, cx);
            v.insert_slash_from_button(window, cx);
        });
        window.refresh();
        let v = chat.read(cx);
        assert!(v.triggers.is_open(), "/ button before space must open menu");
        assert_eq!(
            v.composer.read(cx).value().as_str(),
            "/ foo",
            "repeated / button clicks must not insert / / /"
        );
    });
    // Tab on first `/` action (`New chat`) must NOT execute or close popup.
    let before_sid = visual.update(|_, cx| chat.read(cx).thread.session_id.clone());
    visual.simulate_keystrokes("tab");
    visual.update(|window, cx| {
        window.refresh();
        assert_eq!(chat.read(cx).thread.session_id, before_sid);
        assert!(
            chat.read(cx).triggers.is_open(),
            "Tab on slash action must not execute or dismiss"
        );
    });
    // Esc dismisses and must survive appending `)` and moving left by one.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("/plan", window, cx);
                c.set_selected_range_with_direction(5..5, false, cx);
                c.focus(window, cx);
            });
            v.sync_composer_trigger(true, window, cx);
        });
        window.refresh();
        assert!(chat.read(cx).triggers.is_open());
    });
    visual.simulate_keystrokes("escape");
    visual.simulate_input(")");
    visual.simulate_keystrokes("left");
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            !chat.read(cx).triggers.is_open(),
            "Esc dismissal must survive appending `)` and moving caret left"
        );
        // Select-all (`0..len`) must close popup and never re-open while selection is non-empty.
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("/plan", window, cx);
                let len = c.value().len();
                c.set_selected_range_with_direction(0..len, false, cx);
            });
            v.sync_composer_trigger(false, window, cx);
        });
        window.refresh();
        assert!(
            !chat.read(cx).triggers.is_open(),
            "non-empty selection must never keep trigger popup open"
        );
    });

    // 3. Dir with spaces (`My Docs/`) Tab drill-in keeps popup open; category Backspace exits.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("", window, cx);
                c.focus(window, cx);
            });
        });
        window.refresh();
    });
    visual.simulate_keystrokes("@");
    assert!(wait_for(visual, &|cx| {
        let v = chat.read(cx);
        v.triggers.is_open()
            && !v.triggers.search_in_flight
            && v.triggers.file_results.iter().any(|e| e.path == "My Docs")
    }));
    visual.simulate_keystrokes("tab");
    assert!(
        wait_for(visual, &|cx| {
            let v = chat.read(cx);
            v.triggers.is_open()
                && v.composer.read(cx).value().as_str() == "@My\\ Docs/"
                && v.triggers
                    .file_results
                    .iter()
                    .any(|e| e.path == "My Docs/notes.md")
        }),
        "Tab on dir with spaces must insert escaped @My\\ Docs/ and stay open"
    );

    // Category drill-in + Backspace on empty sub-query returns to all categories.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.set_value("@", window, cx);
                c.set_selected_range_with_direction(1..1, false, cx);
            });
            v.sync_composer_trigger(true, window, cx);
            v.triggers.cat_filter = Some(SpanBayObjectGroup::Flows);
            v.rebuild_trigger_candidates(false, cx);
        });
        window.refresh();
        assert_eq!(
            chat.read(cx).triggers.cat_filter,
            Some(SpanBayObjectGroup::Flows)
        );
    });
    visual.simulate_keystrokes("backspace");
    visual.update(|window, cx| {
        window.refresh();
        assert_eq!(
            chat.read(cx).triggers.cat_filter,
            None,
            "Backspace on empty category query must return to top-level @ list"
        );
        assert!(chat.read(cx).triggers.is_open());
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_file_chip_labels_disambiguate_and_collapse_when_collisions_go(cx: &mut TestAppContext) {
    use std::time::Instant;

    use spanbay_desktop::state::{ComposerChipMeta, disambiguate_file_labels};

    use crate::ui::{InlineToken, InputContent};
    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.run_until_parked();

    // Build a ~4 KiB buffer with 50 file chips (10 colliding `mod.rs` + 40 unique files).
    let mut text = String::new();
    let mut spans = Vec::new();
    for i in 0..50usize {
        let path = if i < 10 {
            format!("crates/pkg{i}/src/mod.rs")
        } else {
            format!("crates/core/src/module_{i:02}.rs")
        };
        let meta = ComposerChipMeta::File {
            path,
            line_start: None,
            line_end: None,
            bytes: Some(256),
        };
        let start = text.len();
        let raw = meta.raw_text();
        text.push_str(&raw);
        let end = text.len();
        text.push_str(" note ");
        spans.push((start..end, meta));
    }
    text.push_str(&"x".repeat(2048));

    visual.update(|window, cx| {
        let mut content = InputContent::new(text.clone());
        for (range, meta) in &spans {
            let tok =
                InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
            content = content.with_token(range.clone(), tok).expect("valid token");
        }
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value(content, window, cx));
            v.recompute_file_chip_disambiguation(cx);
        });
        let toks = view.read(cx).composer.read(cx).tokens().to_vec();
        assert_eq!(toks.len(), 50);
        assert_eq!(toks[0].token().label().as_str(), "pkg0/src/mod.rs");
        assert_eq!(toks[10].token().label().as_str(), "module_10.rs");

        // Compare cached and uncached work in alternating rounds on the same input.
        let mut before_ns = 0u128;
        let mut after_ns = 0u128;
        for round in 0..5usize {
            let run_before = |cx: &mut gpui_kit::App| -> u128 {
                let t0 = Instant::now();
                for _ in 0..40 {
                    let content = view.read(cx).composer.read(cx).content();
                    let spans = content.tokens();
                    let mut file_paths = Vec::with_capacity(spans.len());
                    for (idx, span) in spans.iter().enumerate() {
                        if let Some(ComposerChipMeta::File { path, .. }) =
                            ComposerChipMeta::from_token_id(span.token().id())
                        {
                            file_paths.push((idx, path));
                        }
                    }
                    let borrowed: Vec<(usize, &str)> =
                        file_paths.iter().map(|(i, p)| (*i, p.as_str())).collect();
                    let label_map: std::collections::HashMap<usize, String> =
                        disambiguate_file_labels(&borrowed).into_iter().collect();
                    let mut rebuilt = InputContent::new(content.text().clone());
                    for (idx, span) in spans.iter().enumerate() {
                        let lbl = label_map
                            .get(&idx)
                            .map(String::as_str)
                            .unwrap_or_else(|| span.token().label().as_ref());
                        let tok = InlineToken::new(
                            span.token().id().clone(),
                            span.token().text().clone(),
                        )
                        .with_label(lbl.to_owned());
                        rebuilt = rebuilt.with_token(span.range(), tok).expect("tok");
                    }
                    std::hint::black_box(rebuilt);
                }
                t0.elapsed().as_nanos()
            };
            let run_after = |cx: &mut gpui_kit::App| -> u128 {
                let t0 = Instant::now();
                for _ in 0..40 {
                    view.update(cx, |v, cx| v.recompute_file_chip_disambiguation(cx));
                }
                t0.elapsed().as_nanos()
            };
            if round % 2 == 0 {
                before_ns += run_before(cx);
                after_ns += run_after(cx);
            } else {
                after_ns += run_after(cx);
                before_ns += run_before(cx);
            }
        }
        println!(
            "PERF_50_CHIPS_200_KEYSTROKES: before_ms={:.3} after_ms={:.3} speedup={:.1}x",
            before_ns as f64 / 1_000_000.0,
            after_ns as f64 / 1_000_000.0,
            before_ns as f64 / (after_ns.max(1) as f64),
        );
        assert!(
            after_ns < before_ns,
            "cached recompute ({after_ns} ns) must beat uncached O(T*N) scan ({before_ns} ns)"
        );

        // Removing collisions invalidates the cache key and collapses the surviving label back to `mod.rs`.
        let meta_only = ComposerChipMeta::File {
            path: "crates/pkg0/src/mod.rs".into(),
            line_start: None,
            line_end: None,
            bytes: Some(256),
        };
        let tok_only = InlineToken::new(meta_only.to_token_id(), meta_only.raw_text())
            .with_label("pkg0/src/mod.rs");
        let single_content = InputContent::new(meta_only.raw_text())
            .with_token(0..meta_only.raw_text().len(), tok_only)
            .expect("single token");
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value(single_content, window, cx));
            v.recompute_file_chip_disambiguation(cx);
        });
        assert_eq!(
            view.read(cx).composer.read(cx).tokens()[0]
                .token()
                .label()
                .as_str(),
            "mod.rs",
            "cache miss after removing colliding chips must collapse label back to basename"
        );
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_popup_scroll_reset_slash_ime_guard_and_dangling_queue_edit_recovery(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{agent_queue_add_impl, agent_session_create_impl};
    use spanbay_desktop::core::model::agent::{AgentEnvelope, AgentEvent, AgentSessionInput};
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::state::{ComposerChipMeta, SpanBayObjectGroup};

    use crate::ui::{InlineToken, InputContent};
    use crate::views::chat::ChatView;
    use gpui_kit::EntityInputHandler as _;

    let rt = open_runtime(cx);
    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Scroll IME Queue Recovery".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");
    let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
        rt.state(),
        &created.id,
        vec![HubPart::text("queued turn 1")],
        Vec::new(),
        &[],
        spanbay_desktop::core::model::agent::board::BoardMode::Auto,
    ));
    let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
        rt.state(),
        &created.id,
        vec![HubPart::text("queued turn 2")],
        Vec::new(),
        &[],
        spanbay_desktop::core::model::agent::board::BoardMode::Auto,
    ));
    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(wait_for(visual, &|cx| {
        let v = view.read(cx);
        v.session.as_ref().is_some_and(|s| s.id == created.id) && v.thread.queued_turns.len() == 2
    }));

    // 1. Popup scroll_handle resets to top on query change, close, and category enter/exit.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.focus(window, cx));
        });
    });
    visual.simulate_input("/");
    visual.update(|window, cx| {
        window.refresh();
        assert!(view.read(cx).triggers.is_open());
        view.update(cx, |v, _| {
            v.triggers
                .scroll_handle
                .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-120.)));
        });
        assert!(view.read(cx).triggers.scroll_handle.offset().y < gpui_kit::px(0.));
    });
    // Query change resets scroll to top.
    visual.simulate_input("p");
    visual.update(|window, cx| {
        window.refresh();
        assert_eq!(
            view.read(cx).triggers.scroll_handle.offset().y,
            gpui_kit::px(0.),
            "query change must reset popup scroll_handle to top"
        );
        // Close resets scroll to top.
        view.update(cx, |v, cx| {
            v.triggers
                .scroll_handle
                .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-90.)));
            v.close_trigger_popup(false, cx);
        });
        assert_eq!(
            view.read(cx).triggers.scroll_handle.offset().y,
            gpui_kit::px(0.),
            "closing popup must reset scroll_handle to top"
        );
    });
    // Category enter and exit reset scroll to top.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.set_value("@", window, cx));
            crate::ui::textarea_move_cursor_to_end(&v.composer, window, cx);
            v.sync_composer_trigger(true, window, cx);
            v.triggers.flat_actions = vec![
                crate::views::chat::composer_triggers::TriggerRowAction::OpenCategory(
                    SpanBayObjectGroup::Flows,
                ),
            ];
            v.triggers
                .scroll_handle
                .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-80.)));
            v.apply_trigger_selection(0, false, window, cx);
        });
        assert_eq!(
            view.read(cx).triggers.scroll_handle.offset().y,
            gpui_kit::px(0.),
            "entering category must reset popup scroll_handle to top"
        );
        view.update(cx, |v, cx| {
            v.triggers
                .scroll_handle
                .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-60.)));
            v.exit_category_filter(cx);
        });
        assert_eq!(
            view.read(cx).triggers.scroll_handle.offset().y,
            gpui_kit::px(0.),
            "exiting category must reset popup scroll_handle to top"
        );
    });

    // 2. insert_slash_from_button is a no-op during active IME composition.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.close_trigger_popup(false, cx);
            v.composer.update(cx, |c, cx| {
                c.set_value("", window, cx);
                c.focus(window, cx);
                c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            });
            v.insert_slash_from_button(window, cx);
        });
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "nihao",
            "insert_slash_from_button must not insert `/` during IME composition"
        );
        assert!(!view.read(cx).triggers.is_open());
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.set_value("", window, cx));
        });
    });

    // 3. Dangling editing_queue_id exits edit mode and restores prior draft (text + chips)
    //    on queue_remove, queue_clear, and stream auto-dequeue (QueuedUpdated).
    let make_prior_draft = || {
        let meta = ComposerChipMeta::File {
            path: "src/keep.rs".into(),
            line_start: None,
            line_end: None,
            bytes: Some(12),
        };
        let tok =
            InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
        InputContent::new("@src/keep.rs my unsent draft")
            .with_token(0..12, tok)
            .expect("valid chip")
    };

    // (a) Deleted via queue_remove:
    let q1_id = visual.update(|window, cx| {
        let q1 = view.read(cx).thread.queued_turns[0].id.clone();
        let prior = make_prior_draft();
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value(prior, window, cx));
            v.begin_edit_queued_turn(q1.clone(), window, cx);
            assert_eq!(v.editing_queue_id.as_deref(), Some(q1.as_str()));
            v.queue_remove(q1.clone(), cx);
        });
        q1
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.editing_queue_id.is_none() && !v.thread.queued_turns.iter().any(|q| q.id == q1_id)
        }),
        "queue_remove of edited item must exit edit mode"
    );
    visual.update(|window, cx| {
        window.refresh();
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@src/keep.rs my unsent draft"
        );
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
    });

    // (b) Cleared via queue_clear:
    visual.update(|window, cx| {
        let q2 = view.read(cx).thread.queued_turns[0].id.clone();
        view.update(cx, |v, cx| {
            v.begin_edit_queued_turn(q2.clone(), window, cx);
            assert_eq!(v.editing_queue_id.as_deref(), Some(q2.as_str()));
            v.queue_clear(cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.editing_queue_id.is_none() && v.thread.queued_turns.is_empty()
        }),
        "queue_clear while editing must exit edit mode"
    );
    visual.update(|window, cx| {
        window.refresh();
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@src/keep.rs my unsent draft"
        );
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
    });

    // (c) Auto-dequeued via AgentEvent::QueuedUpdated:
    let q3_list = rt
        .tokio_handle()
        .block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("queued turn 3")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ))
        .expect("seed q3");
    visual.update(|window, cx| {
        let q3_id = q3_list[0].id.clone();
        view.update(cx, |v, cx| {
            v.thread.queued_turns = q3_list;
            v.begin_edit_queued_turn(q3_id.clone(), window, cx);
            assert_eq!(v.editing_queue_id.as_deref(), Some(q3_id.as_str()));
            let env = AgentEnvelope {
                seq: 99,
                first_seq: 1,
                ts_ms: 1,
                run_id: "run-auto-dq".into(),
                event: AgentEvent::QueuedUpdated {
                    session_id: created.id.clone(),
                    queued: Vec::new(),
                    paused: false,
                },
            };
            let fx = v.thread.apply_batch(vec![env]);
            v.handle_effects(fx, cx);
        });
        redraw(window, cx);
        assert!(
            view.read(cx).editing_queue_id.is_none(),
            "auto-dequeue QueuedUpdated must exit edit mode"
        );
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@src/keep.rs my unsent draft"
        );
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_queue_remove_and_clear_notify_when_paused_idle_and_not_editing(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{agent_queue_add_impl, agent_session_create_impl};
    use spanbay_desktop::core::model::agent::AgentSessionInput;
    use spanbay_desktop::core::model::hub::HubPart;

    use crate::views::chat::ChatView;
    use std::cell::Cell;
    use std::rc::Rc;

    let rt = open_runtime(cx);
    let created = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Paused Idle Queue Notify".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");
    let seeded = rt.tokio_handle().block_on(async {
        let _ = agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("queued one")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        )
        .await
        .expect("seed q1");
        agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("queued two")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        )
        .await
        .expect("seed q2")
    });
    assert_eq!(seeded.len(), 2);

    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == created.id)
            && view.read(cx).thread.queued_turns.len() == 2
    }));

    // Put the queue into paused + idle + not-editing state (no active run, no QueuedUpdated).
    let notifies = Rc::new(Cell::new(0usize));
    let notifies_obs = Rc::clone(&notifies);
    let _obs = visual.update(|window, cx| {
        view.update(cx, |v, _| {
            v.thread.active_run = None;
            v.thread.queue_paused = true;
            v.editing_queue_id = None;
        });
        window.refresh();
        cx.observe(&view, move |_, _| {
            notifies_obs.set(notifies_obs.get() + 1);
        })
    });

    // 1. queue_remove must notify ChatView even when not editing and paused/idle.
    notifies.set(0);
    let first_id = visual.update(|_, cx| {
        let id = view.read(cx).thread.queued_turns[0].id.clone();
        view.update(cx, |v, cx| v.queue_remove(id.clone(), cx));
        id
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx).thread.queued_turns.len() == 1
                && !view
                    .read(cx)
                    .thread
                    .queued_turns
                    .iter()
                    .any(|q| q.id == first_id)
                && notifies.get() > 0
        }),
        "queue_remove when paused/idle/not-editing must call cx.notify() and refresh UI"
    );

    // 2. queue_clear must notify ChatView even when not editing and paused/idle.
    notifies.set(0);
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.queue_clear(cx));
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx).thread.queued_turns.is_empty() && notifies.get() > 0
        }),
        "queue_clear when paused/idle/not-editing must call cx.notify() and refresh UI"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_cold_cache_fold_safety_clipboard_ime_focus_undo_and_cross_session_save(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::agent::dto::ContextRef;
    use spanbay_desktop::core::app::{
        SaveRequestInput, agent_queue_add_impl, agent_session_create_impl, request_save_impl,
    };
    use spanbay_desktop::core::model::agent::AgentSessionInput;
    use spanbay_desktop::core::model::ai_request::RequestMode;
    use spanbay_desktop::core::model::hub::HubPart;
    use spanbay_desktop::core::model::{
        AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody,
    };
    use spanbay_desktop::state::{ComposerChipMeta, SYNTHETIC_CHIP_SENTINEL};

    use crate::ui::{Copy, InlineToken, InputContent, Paste};
    use crate::views::chat::ChatView;
    use crate::views::chat::composer_triggers_tokens::extract_payload_from_content;
    use gpui_kit::component::input::Undo;
    use gpui_kit::{ClipboardItem, EntityInputHandler as _, Focusable as _};

    let rt = open_runtime(cx);
    workspace_create_impl(rt.state(), "ws-fold".into(), "Fold WS".into())
        .expect("create workspace");
    request_save_impl(
        rt.state(),
        SaveRequestInput {
            id: "req-fold-1".into(),
            workspace_id: "ws-fold".into(),
            collection_id: None,
            folder_id: None,
            name: "/refunds".into(),
            protocol: ProtocolKind::HttpRest,
            method: HttpMethod::Post,
            url: "https://api.acme.dev/v1/refunds".into(),
            query_params: Vec::new(),
            path_variables: Vec::new(),
            headers: Vec::new(),
            auth: AuthConfig::None,
            body: RequestBody::None,
            network_options: NetworkOptions::default(),
            assertions: Vec::new(),
            description: String::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: 0,
            mode: RequestMode::Http,
            ai: None,
            examples: None,
        },
    )
    .expect("seed request");

    let sess_a = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session A".into()),
            spanbay_workspace_id: Some("ws-fold".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session A");
    let sess_b = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session B".into()),
            spanbay_workspace_id: Some("ws-fold".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session B");

    let expected_ref = ContextRef::Request {
        workspace_id: "ws-fold".into(),
        request_id: "req-fold-1".into(),
    };
    let seeded_q = rt
        .tokio_handle()
        .block_on(agent_queue_add_impl(
            rt.state(),
            &sess_a.id,
            vec![HubPart::text("@POST /refunds recheck 429")],
            Vec::new(),
            std::slice::from_ref(&expected_ref),
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ))
        .expect("seed queued turn");
    let q_id = seeded_q[0].id.clone();

    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == sess_a.id)
            && !view.read(cx).thread.queued_turns.is_empty()
    }));

    // 2a. Typing before synthetic sentinel (`hi\u{FFFC}@POST /refunds`) must NOT drop ContextRef.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.composer.update(cx, |c, cx| {
                c.set_selected_range(0..0, cx);
                c.insert("hi", window, cx);
            });
        });
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .composer
            .read(cx)
            .tokens()
            .first()
            .is_some_and(|t| t.token().label().as_str() == "/refunds")
    }));
    visual.update(|window, cx| {
        window.refresh();
        let (text, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
        assert_eq!(text, "hi@POST /refunds recheck 429");
        assert_eq!(
            ctxs,
            vec![expected_ref.clone()],
            "boundary mismatch must keep synthetic token and ContextRef intact"
        );
        assert!(!text.contains(SYNTHETIC_CHIP_SENTINEL));
        view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
    });

    // 2b. Copy/Paste and bare `\u{FFFC}` extraction never leak `\u{FFFC}`.
    let bare_content = InputContent::new(format!("abc{SYNTHETIC_CHIP_SENTINEL}def"));
    let (bare_extracted, _, _, _) = extract_payload_from_content(&bare_content);
    assert_eq!(bare_extracted, "abcdef");

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.composer.update(cx, |c, cx| {
                c.focus(window, cx);
                let len = c.value().len();
                c.set_selected_range(0..len, cx);
            });
        });
        redraw(window, cx);
        window.dispatch_action(Box::new(Copy), cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(
            !copied.contains(SYNTHETIC_CHIP_SENTINEL),
            "Copy must not place bare sentinel onto clipboard: {copied:?}"
        );
        assert_eq!(copied, "@POST /refunds recheck 429");

        // Pasting raw clipboard text containing bare `\u{FFFC}` strips it cleanly.
        cx.write_to_clipboard(ClipboardItem::new_string(format!(
            "pasted{SYNTHETIC_CHIP_SENTINEL}clean"
        )));
        view.update(cx, |v, cx| {
            v.cancel_edit_queued_turn(window, cx);
            v.composer.update(cx, |c, cx| {
                c.set_value("", window, cx);
                c.focus(window, cx);
            });
        });
        redraw(window, cx);
        window.dispatch_action(Box::new(Paste), cx);
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "pastedclean",
            "Paste must strip bare sentinel characters"
        );
    });
    // 3b & 3d. Fold during render must NOT steal focus from another input, and Undo after fold
    // must NOT resurrect `\u{FFFC}` or produce duplicate chips.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.search_input.update(cx, |s, cx| s.focus(window, cx));
        });
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .composer
            .read(cx)
            .tokens()
            .first()
            .is_some_and(|t| t.token().label().as_str() == "/refunds")
    }));
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            view.read(cx)
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window),
            "folding during render must not steal focus from search_input"
        );
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@POST /refunds recheck 429"
        );
        // Focus composer and dispatch Undo: must NOT resurrect `\u{FFFC}` or duplicate chip.
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| c.focus(window, cx));
        });
        redraw(window, cx);
        window.dispatch_action(Box::new(Undo), cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        let after_undo = view.read(cx).composer.read(cx).value().to_string();
        assert!(
            !after_undo.contains(SYNTHETIC_CHIP_SENTINEL),
            "Undo after fold must never resurrect sentinel: {after_undo:?}"
        );
        assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
        view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
    });

    // 3c. Cursor inside target text defers fold and retries once cursor exits.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.composer
                .update(cx, |c, cx| c.set_selected_range(8..8, cx));
        });
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .composer
            .read(cx)
            .tokens()
            .first()
            .is_some_and(|t| t.token().label().as_str() == "/refunds")
    }));
    visual.update(|window, cx| {
        window.refresh();
        assert!(
            view.read(cx).triggers.pending_synthetic_chip_fold,
            "fold must remain pending while caret sits inside target text"
        );
        assert!(
            view.read(cx)
                .composer
                .read(cx)
                .value()
                .contains(SYNTHETIC_CHIP_SENTINEL)
        );
        view.update(cx, |v, cx| {
            let end = v.composer.read(cx).value().len();
            v.composer
                .update(cx, |c, cx| c.set_selected_range(end..end, cx));
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@POST /refunds recheck 429",
            "moving caret out of target text must complete deferred fold"
        );
        assert!(!view.read(cx).triggers.pending_synthetic_chip_fold);
        view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
    });

    // 3e. Hydration completing during active IME composition defers upgrade and retries on commit.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.triggers.chip_meta_cache.clear();
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.composer.update(cx, |c, cx| {
                c.focus(window, cx);
                c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            });
        });
    });
    assert!(
        wait_for(visual, &|cx| view
            .read(cx)
            .triggers
            .pending_chip_meta_upgrade),
        "hydration during IME composition must defer label upgrade instead of dropping it"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer.update(cx, |c, cx| {
                c.replace_text_in_range(None, "你好", window, cx);
            });
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert_eq!(
            view.read(cx).composer.read(cx).value().as_str(),
            "@POST /refunds recheck 429你好",
            "committing IME must apply deferred upgrade and fold without losing committed text"
        );
        assert_eq!(
            view.read(cx).composer.read(cx).tokens()[0]
                .token()
                .label()
                .as_str(),
            "/refunds"
        );
        view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
    });

    // 3a. Cross-session save_edited_queued_turn restores prior_draft to original session A.
    visual.update(|window, cx| {
        let file_meta = ComposerChipMeta::File {
            path: "src/keep_a.rs".into(),
            line_start: None,
            line_end: None,
            bytes: Some(42),
        };
        let prior_tok = InlineToken::new(file_meta.to_token_id(), file_meta.raw_text())
            .with_label(file_meta.base_label());
        let prior_content = InputContent::new("@src/keep_a.rs unsent draft in A")
            .with_token(0..14, prior_tok)
            .expect("valid chip");
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value(prior_content, window, cx));
            v.begin_edit_queued_turn(q_id.clone(), window, cx);
            v.save_edited_queued_turn(window, cx);
            // Immediately switch to session B before the async queue update completes.
            v.open_session(sess_b.id.clone(), cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.thread.session_id == sess_b.id
                && v.drafts.get(&sess_a.id) == Some("@src/keep_a.rs unsent draft in A")
                && v.drafts.get_tokens(&sess_a.id).len() == 1
        }),
        "saving edited queued turn after switching sessions must restore prior_draft to original session"
    );
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            v.composer.read(cx).value().is_empty(),
            "session A prior draft must not leak into session B composer"
        );
    });

    rt.shutdown_blocking();
}
