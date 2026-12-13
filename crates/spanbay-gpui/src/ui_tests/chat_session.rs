//! Chat sessions: switching with pending work, new-chat drafts and the model label.

use super::support::{wait_for_ticking as wait_for, *};

#[gpui_kit::test]
fn chat_session_switch_during_pending_submit_and_approve_plan_preserves_draft_and_chips(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::AgentSessionInput;
    use spanbay_desktop::state::ComposerChipMeta;

    use crate::ui::{InlineToken, InputContent};
    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let sess_a = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session A".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create sess_a");
    let sess_b = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session B".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create sess_b");
    let (view, visual) = cx.add_window_view(ChatView::new);

    // Open Session A.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == sess_a.id)
    }));

    let make_chip_content = |suffix: &str| {
        let meta = ComposerChipMeta::File {
            path: "src/lib.rs".into(),
            line_start: None,
            line_end: None,
            bytes: Some(42),
        };
        let tok =
            InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
        InputContent::new(format!("@src/lib.rs {suffix}"))
            .with_token(0..11, tok)
            .expect("valid chip")
    };

    // 1. Submit on Session A (the composer sees a model the store does not have, so the core
    //    refuses the start), immediately switch to Session B before async dispatch completes.
    visual.update(|window, cx| {
        let content = make_chip_content("check timeout");
        view.update(cx, |v, cx| {
            v.available_models = vec![crate::views::chat::ModelOption {
                provider_id: "ghost".into(),
                provider_name: "Ghost".into(),
                model_id: "ghost-1".into(),
                enabled: true,
                context_tokens: None,
                reasoning: false,
                tools: true,
                vision: false,
            }];
            v.composer
                .update(cx, |c, cx| c.set_value(content, window, cx));
            v.send_message(window, cx);
            assert!(v.submitting_sessions.contains(&sess_a.id));
            v.open_session(sess_b.id.clone(), cx);
        });
        let v = view.read(cx);
        assert_eq!(v.thread.session_id, sess_b.id);
        assert!(
            !v.is_submitting() && !v.is_run_active(),
            "switching to Session B while A is submitting must NOT lock B into running state"
        );
    });
    // Let Session B load and type a draft into Session B.
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == sess_b.id)
    }));
    visual.update(|window, cx| {
        window.refresh();
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value("draft for B", window, cx));
        });
    });
    // Wait for Session A's failed dispatch_run callback to clear submitting and save A's draft.
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.submitting_sessions.contains(&sess_a.id) && v.drafts.get(&sess_a.id).is_some()
        }),
        "failed background dispatch_run must clear submitting for A and write A's draft backup"
    );
    visual.update(|window, cx| {
        window.refresh();
        let v = view.read(cx);
        assert!(!v.is_submitting() && !v.is_run_active());
        assert_eq!(
            v.composer.read(cx).value().as_str(),
            "draft for B",
            "Session B composer must NOT be overwritten by Session A's failed submit"
        );
        assert_eq!(v.drafts.get(&sess_a.id), Some("@src/lib.rs check timeout"));
        assert_eq!(v.drafts.get_tokens(&sess_a.id).len(), 1);
    });

    // Switch back to Session A -> draft + inline chip are restored verbatim.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
    });
    assert!(wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == sess_a.id)
    }));
    visual.update(|window, cx| {
        window.refresh();
        let v = view.read(cx);
        assert_eq!(
            v.composer.read(cx).value().as_str(),
            "@src/lib.rs check timeout"
        );
        assert_eq!(v.composer.read(cx).tokens().len(), 1);
    });

    // 2. approve_plan failure restores composer text AND inline chips via ComposerSubmitBackup.
    visual.update(|window, cx| {
        let content = make_chip_content("approve note");
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value(content, window, cx));
            v.status_msg = None;
            v.approve_plan(None, window, cx);
        });
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
        "approve_plan without an open plan gate must fail and trigger rollback"
    );
    visual.update(|window, cx| {
        window.refresh();
        let v = view.read(cx);
        assert_eq!(
            v.composer.read(cx).value().as_str(),
            "@src/lib.rs approve note"
        );
        assert_eq!(
            v.composer.read(cx).tokens().len(),
            1,
            "approve_plan rollback must preserve inline chips"
        );
    });

    rt.shutdown_blocking();
}

/// Polls (advancing the clock and redrawing) until `pred` holds.
fn chat_wait_for(
    visual: &mut gpui_kit::VisualTestContext,
    pred: &dyn Fn(&gpui_kit::App) -> bool,
) -> bool {
    poll_until_ticking(visual, |visual| {
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            pred(cx)
        })
    })
}

#[gpui_kit::test]
fn chat_new_chat_draft_and_attachments_survive_switching_chats(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::{AgentAttachment, AgentSessionInput, AttachmentKind};

    use crate::views::chat::ChatView;

    let rt = open_runtime(cx);
    let other = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Other".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session");
    let (view, visual) = cx.add_window_view(ChatView::new);
    // The view opens the newest chat on load; start from the chat that has no session yet.
    assert!(chat_wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == other.id)
    }));
    visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(String::new(), cx)));
    visual.run_until_parked();
    let attachment = AgentAttachment {
        id: "att-new".into(),
        sha256: String::new(),
        name: "notes.txt".into(),
        media_type: "text/plain".into(),
        size_bytes: 4,
        kind: AttachmentKind::Text,
        width: None,
        height: None,
        thumb_data_url: None,
        lines: Some(1),
        created_at_ms: 1,
        removed: false,
    };

    // Write in the chat that has no session yet, then open another chat.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value("unsent idea", window, cx));
            v.pending_attachments = vec![attachment.clone()];
            v.open_session(other.id.clone(), cx);
        });
    });
    assert!(chat_wait_for(visual, &|cx| {
        view.read(cx)
            .session
            .as_ref()
            .is_some_and(|s| s.id == other.id)
    }));
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.drafts.get("__new__"), Some("unsent idea"));
        assert_eq!(v.composer.read(cx).value().as_str(), "");
        assert!(v.pending_attachments.is_empty());
    });

    // Back in the new chat, the text and the attachment are there again.
    visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(String::new(), cx)));
    assert!(chat_wait_for(visual, &|cx| {
        view.read(cx).composer.read(cx).value().as_str() == "unsent idea"
    }));
    visual.update(|_, cx| {
        assert_eq!(view.read(cx).pending_attachments, vec![attachment.clone()]);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_stop_while_the_new_chat_is_created_starts_no_run(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{
        AgentPageRequest, agent_session_get_impl, llm_model_save_impl, llm_provider_save_impl,
    };
    use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
    use spanbay_desktop::core::llm::{
        providers::Provider,
        records::{ModelSource, ProviderModel},
    };

    use crate::views::chat::ChatView;

    cx.background_executor.allow_parking();
    // Creating a chat with a model needs the gateway, which needs the on-disk database.
    let temp = tempfile::tempdir().expect("temp data dir");
    let rt = Arc::new(
        DesktopRuntime::open_at(&temp.path().join("spanbay.sqlite3")).expect("disk runtime"),
    );
    let settings = settings_get_impl(rt.state());
    // A usable model that is never reached: the chat can be created, a run would fail.
    let provider = llm_provider_save_impl(
        rt.state(),
        Provider {
            name: "Offline".to_owned(),
            category: "local".to_owned(),
            base_url: "http://127.0.0.1:9".to_owned(),
            auth: AuthStyle::None,
            endpoints: vec![ProviderEndpoint {
                protocol: Protocol::OpenaiChat,
                path_prefix: "/v1".to_owned(),
                auth: None,
                url_mode: Default::default(),
                enabled: true,
            }],
            ..Provider::default()
        },
    )
    .expect("seed provider");
    llm_model_save_impl(
        rt.state(),
        ProviderModel {
            provider_id: provider.id.clone(),
            model_id: "offline-1".to_owned(),
            source: ModelSource::Manual,
            enabled: true,
            ..ProviderModel::default()
        },
    )
    .expect("seed model");
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
    });
    let (view, visual) = cx.add_window_view(ChatView::new);
    assert!(chat_wait_for(visual, &|cx| {
        view.read(cx).available_models.iter().any(|m| m.enabled)
    }));

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer
                .update(cx, |c, cx| c.set_value("do not run", window, cx));
            v.send_message(window, cx);
            assert!(v.is_submitting(), "the chat is being created");
            v.stop_active_run(cx);
            assert!(!v.is_run_active(), "Stop ends the pending turn at once");
            assert!(v.pending_user_text.is_none());
        });
    });
    assert!(
        chat_wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.thread.session_id.is_empty() && v.composer.read(cx).value().as_str() == "do not run"
        }),
        "the created chat opens with the message back in the composer"
    );
    let sid = visual.update(|_, cx| view.read(cx).thread.session_id.clone());
    let detail = agent_session_get_impl(rt.state(), &sid, AgentPageRequest::default())
        .expect("created chat");
    assert!(detail.messages.is_empty(), "no turn was sent");
    assert!(rt.state().agent.runs.active_for_session(&sid).is_none());

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_refused_edit_keeps_the_dialog_text_and_kept_attachments(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::AgentSessionInput;

    use crate::ui::Tone;
    use crate::views::chat::{ChatModal, ChatView, EditAttachment};

    let rt = open_runtime(cx);
    // No model: the core refuses the edit before touching the chat.
    let sess = agent_session_create_impl(rt.state(), AgentSessionInput::default())
        .expect("create session");
    let (view, visual) = cx.add_window_view(ChatView::new);
    visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(sess.id.clone(), cx)));
    assert!(chat_wait_for(visual, &|cx| view.read(cx).session.is_some()));

    let kept = EditAttachment {
        id: "att-1".into(),
        name: "a.png".into(),
    };
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.modal_textarea
                .update(cx, |s, cx| s.set_value("edited text", window, cx));
            // The user removed the second chip in the dialog.
            v.active_modal = Some(ChatModal::EditMessage {
                message_id: "msg-1".into(),
                attachments: vec![kept.clone()],
                submitting: false,
            });
            let before = v.pending_task_count();
            v.confirm_edit_message_with_undo("msg-1".into(), false, cx);
            assert!(matches!(
                &v.active_modal,
                Some(ChatModal::EditMessage {
                    submitting: true,
                    ..
                })
            ));
            // A second click while the first edit is out sends nothing.
            v.confirm_edit_message_with_undo("msg-1".into(), false, cx);
            assert_eq!(v.pending_task_count(), before + 1, "one edit request");
        });
    });
    assert!(chat_wait_for(visual, &|cx| {
        view.read(cx)
            .status_msg
            .as_ref()
            .is_some_and(|(tone, _)| *tone == Tone::Danger)
    }));
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            matches!(
                &v.active_modal,
                Some(ChatModal::EditMessage { message_id, attachments, submitting: false })
                    if message_id == "msg-1" && *attachments == vec![kept.clone()]
            ),
            "a refused edit keeps the dialog and its chips"
        );
        assert_eq!(v.modal_textarea.read(cx).value().as_str(), "edited text");
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn chat_auto_model_label_names_the_model_a_new_chat_uses(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::settings_update_impl;
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

    use crate::views::chat::{ChatView, ModelOption};

    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
    let settings = settings_update_impl(
        rt.state(),
        CoreSection::Ai,
        &serde_json::json!({ "agent": { "default_target": {
            "kind": "pinned", "provider_id": "p-b", "key_id": null, "model": "m-b"
        } } }),
    )
    .expect("set default target");
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
    });
    let (view, visual) = cx.add_window_view(ChatView::new);
    let idle = |cx: &gpui_kit::App| view.read(cx).catalog_and_board_idle();
    assert!(chat_wait_for(visual, &idle));
    let option = |provider: &str, model: &str| ModelOption {
        provider_id: provider.into(),
        provider_name: provider.into(),
        model_id: model.into(),
        enabled: true,
        context_tokens: None,
        reasoning: false,
        tools: true,
        vision: false,
    };
    visual.update(|_, cx| {
        view.update(cx, |v, _| {
            v.available_models = vec![option("p-a", "m-a"), option("p-b", "m-b")];
        });
        assert_eq!(
            view.read(cx).auto_model_label(cx).as_deref(),
            Some("p-b / m-b"),
            "the label names the default target, not the first listed model"
        );
        view.update(cx, |v, _| v.available_models.clear());
        assert_eq!(view.read(cx).auto_model_label(cx), None);
    });

    rt.shutdown_blocking();
}
