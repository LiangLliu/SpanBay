//! Session use-case tests: create, get, list, update, tombstone delete and restore, search,
//! export, and the message-list edits.

use spanbay_llm::llm::hub::{HubCitation, HubDocument, HubDocumentSource, HubImage, HubUsage};
use spanbay_model::agent::{
    AgentRunKind, AgentRunStatus, AgentRunSummary, AgentSessionDetail, AgentSessionFilter,
    AgentTodoItem, AgentTodoStatus, MessageContextRef, ReasoningEffort,
};
use spanbay_model::settings::ToolApproval;
use spanbay_store::{agent, workspace, write};

use super::*;
use crate::agent_service::{
    agent_message_prepare_edit, agent_message_prepare_retry, agent_session_delete_message,
    agent_session_delete_message_preview, agent_session_export_redacted, agent_session_restore,
    agent_session_search,
};

fn run_row(id: &str, session_id: &str, status: AgentRunStatus) -> AgentRunSummary {
    AgentRunSummary {
        run_id: id.to_owned(),
        session_id: session_id.to_owned(),
        kind: AgentRunKind::Main,
        parent_run_id: None,
        parent_call_id: None,
        status,
        model_label: "m".to_owned(),
        target: None,
        iterations: 0,
        usage: HubUsage::default(),
        cost_micro_usd: 0,
        started_at_ms: 1,
        finished_at_ms: None,
        last_event_ms: None,
        last_step: None,
        stop_reason: None,
        error_kind: None,
        error: None,
        last_seq: 0,
        failure: None,
        role: None,
        cost_currency: None,
        cap_inapplicable: None,
        status_detail: None,
        resume: None,
    }
}

fn get(state: &AppState, id: &str) -> AgentSessionDetail {
    agent_session_get(state, id, AgentPageRequest::default()).expect("get")
}

fn todo(id: &str, content: &str, status: AgentTodoStatus) -> AgentTodoItem {
    AgentTodoItem {
        id: id.to_owned(),
        content: content.to_owned(),
        status,
    }
}

fn text_part(text: &str) -> Vec<HubPart> {
    vec![HubPart::text(text)]
}

fn put_attachment(state: &AppState, attachment_id: &str, name: &str) {
    use spanbay_model::agent::{AgentAttachment, AttachmentKind};
    state
        .db()
        .write(|tx| {
            agent::insert_attachment(
                tx,
                &AgentAttachment {
                    id: attachment_id.to_owned(),
                    sha256: format!("sha-{attachment_id}"),
                    name: name.to_owned(),
                    media_type: "image/png".to_owned(),
                    size_bytes: 12,
                    kind: AttachmentKind::Image,
                    width: Some(4),
                    height: Some(3),
                    thumb_data_url: None,
                    removed: false,
                    lines: None,
                    created_at_ms: 7,
                },
            )
        })
        .expect("attachment");
}

fn image_ref(attachment_id: &str) -> HubPart {
    HubPart::Image {
        image: HubImage::AttachmentRef {
            attachment_id: attachment_id.to_owned(),
            media_type: "image/png".to_owned(),
        },
        detail: None,
    }
}

fn chat(state: &AppState, title: &str) -> AgentSession {
    let made = session(state, title);
    for (id, role, text, at) in [
        ("u1", AgentRole::User, "first question", 1),
        ("a1", AgentRole::Assistant, "first answer", 2),
        ("u2", AgentRole::User, "second question", 3),
        ("a2", AgentRole::Assistant, "second answer", 4),
    ] {
        append(state, &message(&made.id, id, role, text, at));
    }
    made
}

fn tool_message_ids(detail: &AgentSessionDetail) -> Vec<&str> {
    detail.messages.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn create_and_update_apply_defaults_overrides_workspaces_and_validations() {
    let state = state();
    let root = TempDir::new("ws-session");
    let canonical =
        spanbay_base::platform::normalize_display_path(&fs::canonicalize(root.path()).expect("c"));
    settings_update(
        &state,
        SettingsSection::Ai,
        &json!({"agent": {
            "default_target": {"kind": "named", "name": "fast"},
            "default_effort": "high",
            "default_permission_mode": "ask",
            "default_workspace": root.path().to_string_lossy(),
        }}),
    )
    .expect("settings");

    let defaulted = agent_session_create(&state, AgentSessionInput::default()).expect("ok");
    assert_eq!(defaulted.title, "New chat");
    assert!(!defaulted.title_locked);
    assert_eq!(defaulted.permission_mode, ToolApproval::Ask);
    assert_eq!(defaulted.reasoning_effort, Some(ReasoningEffort::High));
    assert_eq!(defaulted.workspace_dir.as_deref(), Some(canonical.as_str()));

    let custom = agent_session_create(
        &state,
        AgentSessionInput {
            title: Some("  Spaced \n title  ".to_owned()),
            workspace_dir: Some("   ".to_owned()),
            permission_mode: Some(ToolApproval::AutoAll),
            instructions: Some("Answer in French.".to_owned()),
            web_enabled: Some(true),
            ..AgentSessionInput::default()
        },
    )
    .expect("ok");
    assert_eq!(custom.title, "Spaced title");
    assert!(custom.title_locked && custom.workspace_dir.is_none());
    assert_eq!(custom.instructions.as_deref(), Some("Answer in French."));

    for bad_ws in ["relative/dir", "missing/path"] {
        assert!(matches!(
            agent_session_create(
                &state,
                AgentSessionInput {
                    workspace_dir: Some(bad_ws.to_owned()),
                    ..AgentSessionInput::default()
                }
            ),
            Err(AppError::Validation { .. })
        ));
    }

    let todos = vec![todo("1", "write tests", AgentTodoStatus::Completed)];
    let updated = agent_session_update(
        &state,
        &custom.id,
        AgentSessionPatch {
            title: Some("Renamed".to_owned()),
            workspace_dir: Some(root.path().to_string_lossy().into_owned()),
            todos: Some(todos.clone()),
            instructions: Some(String::new()),
            reasoning_effort: Some(None),
            pinned: Some(true),
            archived: Some(true),
            ..AgentSessionPatch::default()
        },
    )
    .expect("updates");
    assert_eq!(updated.workspace_dir.as_deref(), Some(canonical.as_str()));
    assert_eq!(updated.todos, todos);
    assert_eq!(updated.instructions, None);
    assert_eq!(updated.reasoning_effort, None);
    assert!(updated.pinned_at_ms.is_some() && updated.archived_at_ms.is_some());

    // Instructions the prompt would cut are refused instead of being cut silently.
    let instructions = |text: String| AgentSessionPatch {
        instructions: Some(text),
        ..AgentSessionPatch::default()
    };
    assert!(matches!(
        agent_session_update(&state, &custom.id, instructions("é".repeat(2001))),
        Err(AppError::Validation { .. })
    ));
    let longest = agent_session_update(&state, &custom.id, instructions("é".repeat(2000)))
        .expect("2,000 characters fit");
    assert_eq!(
        longest.instructions.map(|text| text.chars().count()),
        Some(2000)
    );

    // Duplicate todo IDs are rejected.
    assert!(matches!(
        agent_session_update(
            &state,
            &custom.id,
            AgentSessionPatch {
                todos: Some(vec![
                    todo("1", "a", AgentTodoStatus::Pending),
                    todo("1", "b", AgentTodoStatus::Pending),
                ]),
                ..AgentSessionPatch::default()
            }
        ),
        Err(AppError::Validation { .. })
    ));
    assert!(matches!(
        agent_session_get(&state, "missing", AgentPageRequest::default()),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn list_search_and_get_page_turns_live_run_and_attachments() {
    use spanbay_agent::agent::registry::ActiveRun;
    use spanbay_base::cancel::CancelToken;
    use spanbay_model::agent::AgentEvent;

    let state = state();
    let made = session(&state, "Long");
    put_attachment(&state, "att1", "one.png");
    let mut first = message(&made.id, "u1", AgentRole::User, "deploy the service", 1);
    first.parts.push(image_ref("att1"));
    append(&state, &first);
    append(
        &state,
        &message(&made.id, "a1", AgentRole::Assistant, "r", 1),
    );
    for i in 2..=55 {
        append(
            &state,
            &message(&made.id, &format!("u{i}"), AgentRole::User, "q", i),
        );
        append(
            &state,
            &message(&made.id, &format!("a{i}"), AgentRole::Assistant, "r", i),
        );
    }
    state
        .db()
        .write(|tx| {
            agent::insert_agent_run(
                tx,
                &run_row("live", &made.id, AgentRunStatus::WaitingApproval),
            )
        })
        .expect("run");

    let hits = agent_session_search(&state, "deploy", None).expect("search");
    assert_eq!(hits[0].message_id, "u1");
    assert!(matches!(
        agent_session_list(&state, None, None, Some("junk".to_owned())),
        Err(AppError::Validation { .. })
    ));

    let newest = get(&state, &made.id);
    assert_eq!(newest.messages.len(), 100);
    assert!(newest.has_more);
    assert_eq!(newest.runs[0].run_id, "live");

    let older = agent_session_get(
        &state,
        &made.id,
        AgentPageRequest {
            before_seq: Some(newest.messages[0].seq),
            limit: None,
            ..AgentPageRequest::default()
        },
    )
    .expect("older");
    assert_eq!(older.messages[0].attachments[0].name, "one.png");

    let run = ActiveRun::new(
        run_row("main", &made.id, AgentRunStatus::Running),
        CancelToken::new(),
    );
    state.agent.runs.register(&run).expect("register");
    run.emit(AgentEvent::TextDelta {
        text: "so far".into(),
    });
    assert_eq!(get(&state, &made.id).live.expect("live").run_id, "main");
    state.agent.runs.finish("main");
}

#[test]
fn delete_is_a_tombstone_until_restored_or_purged() {
    let state = state();
    let made = chat(&state, "Doomed");
    agent_session_delete(&state, &made.id).expect("deletes");
    assert!(matches!(
        agent_session_get(&state, &made.id, AgentPageRequest::default()),
        Err(AppError::NotFound { .. })
    ));
    assert!(
        agent_session_list(&state, Some(AgentSessionFilter::default()), None, None)
            .unwrap()
            .sessions
            .is_empty()
    );

    let back = agent_session_restore(&state, &made.id).expect("restores");
    assert_eq!(back.deleted_at_ms, None);
    assert_eq!(get(&state, &made.id).messages.len(), 4);

    agent_session_delete(&state, &made.id).expect("deletes again");
    state
        .db()
        .write(|tx| agent::purge_deleted_sessions(tx, i64::MAX))
        .expect("purge");
    assert!(matches!(
        agent_session_restore(&state, &made.id),
        Err(AppError::NotFound { .. })
    ));
}

/// Gives `made` a model, so an edit or retry may truncate it.
fn with_model(state: &AppState, made: &AgentSession) -> AgentSession {
    agent_session_update(
        state,
        &made.id,
        AgentSessionPatch {
            target: Some(spanbay_model::agent::AgentTarget::Named {
                name: "fast".into(),
            }),
            ..AgentSessionPatch::default()
        },
    )
    .expect("set target")
}

#[test]
fn retry_replaces_the_last_answer_and_delete_removes_later_messages() {
    let state = state();
    let made = with_model(&state, &chat(&state, "Linear"));
    let opener = agent_message_prepare_retry(&state, &made.id, "a2").expect("retry");
    assert_eq!(opener.id, "u2");
    assert_eq!(tool_message_ids(&get(&state, &made.id)), ["u1", "a1", "u2"]);
    append(
        &state,
        &message(&made.id, "a2b", AgentRole::Assistant, "alt", 9),
    );
    assert_eq!(
        tool_message_ids(&get(&state, &made.id)),
        ["u1", "a1", "u2", "a2b"]
    );

    let preview = agent_session_delete_message_preview(&state, &made.id, "u2").expect("preview");
    assert_eq!(preview.messages, 2);
    let after_del = agent_session_delete_message(&state, &made.id, "u2").expect("deletes");
    assert_eq!(tool_message_ids(&after_del), ["u1", "a1"]);

    // An active run blocks truncation and deletion; the chat stays as it was.
    state
        .db()
        .write(|tx| {
            agent::insert_agent_run(tx, &run_row("live", &made.id, AgentRunStatus::Running))
        })
        .expect("run");
    assert!(matches!(
        agent_message_prepare_retry(&state, &made.id, "a1"),
        Err(AppError::Conflict { .. })
    ));
    assert!(matches!(
        agent_session_delete_message(&state, &made.id, "u1"),
        Err(AppError::Conflict { .. })
    ));
    assert_eq!(tool_message_ids(&get(&state, &made.id)), ["u1", "a1"]);
}

#[test]
fn edit_truncates_from_the_edited_message_and_validates_parts() {
    let state = state();
    let made = with_model(&state, &chat(&state, "Editable"));
    put_attachment(&state, "att", "pic.png");
    let mut original = message(&made.id, "u3", AgentRole::User, "look at this", 5);
    original.parts.push(image_ref("att"));
    original.meta.skills = vec!["pdf".to_owned()];
    append(&state, &original);
    append(
        &state,
        &message(&made.id, "a3", AgentRole::Assistant, "seen", 6),
    );

    let edited = agent_message_prepare_edit(
        &state,
        &made.id,
        "u3",
        vec![HubPart::text("look at that"), image_ref("att")],
    )
    .expect("edits");
    assert_eq!(
        tool_message_ids(&get(&state, &made.id)),
        ["u1", "a1", "u2", "a2", edited.id.as_str()]
    );
    assert_eq!(edited.meta.skills, ["pdf"]);
    assert_eq!(edited.attachments.len(), 1);

    for bad_parts in [
        vec![],
        text_part("   "),
        vec![HubPart::Document {
            document: HubDocument {
                media_type: "text/plain".to_owned(),
                name: None,
                source: HubDocumentSource::Text {
                    text: "x".to_owned(),
                },
            },
        }],
    ] {
        assert!(matches!(
            agent_message_prepare_edit(&state, &made.id, "u2", bad_parts),
            Err(AppError::Validation { .. })
        ));
    }
    assert!(matches!(
        agent_message_prepare_edit(&state, &made.id, "a2", text_part("x")),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn edit_keeps_the_attached_contexts_and_replaces_only_the_written_text() {
    let state = state();
    let made = with_model(&state, &chat(&state, "With context"));
    let block = "<context kind=\"file\" label=\"src/router.rs:10-20\">\nfn retry() {}\n</context>";
    let reference = MessageContextRef {
        kind: "file".to_owned(),
        label: "src/router.rs:10-20".to_owned(),
        id: None,
    };
    let mut original = message(&made.id, "u3", AgentRole::User, "Explain the retry bug", 5);
    original.parts.push(HubPart::text(block));
    original.meta.contexts = vec![reference.clone()];
    append(&state, &original);

    let edited = agent_message_prepare_edit(
        &state,
        &made.id,
        "u3",
        text_part("Explain the retry bug in detail"),
    )
    .expect("edits");
    assert_eq!(
        edited.parts,
        [
            HubPart::text("Explain the retry bug in detail"),
            HubPart::text(block)
        ]
    );
    assert_eq!(edited.meta.contexts, [reference]);
    assert_eq!(
        edited.user_visible_text(),
        "Explain the retry bug in detail"
    );
}

#[test]
fn export_renders_markdown_and_json_of_the_messages_after_a_retry() {
    let state = state();
    let made = with_model(&state, &session(&state, "Export me"));
    put_attachment(&state, "att", "diagram.png");
    let mut question = message(&made.id, "u1", AgentRole::User, "Describe the diagram", 1);
    question.parts.push(image_ref("att"));
    append(&state, &question);
    let mut answer = message(&made.id, "a1", AgentRole::Assistant, "It shows a graph.", 2);
    if let HubPart::Text { citations, .. } = &mut answer.parts[0] {
        citations.push(HubCitation {
            url: "https://example.test/src".to_owned(),
            title: "Source".to_owned(),
            snippet: None,
            start_index: None,
            end_index: None,
        });
    }
    append(&state, &answer);
    agent_message_prepare_retry(&state, &made.id, "a1").expect("retry");
    append(
        &state,
        &message(&made.id, "a1b", AgentRole::Assistant, "Second opinion", 9),
    );
    agent_session_update(
        &state,
        &made.id,
        AgentSessionPatch {
            todos: Some(vec![todo("1", "done thing", AgentTodoStatus::Completed)]),
            ..AgentSessionPatch::default()
        },
    )
    .expect("todos");

    let markdown =
        agent_session_export_redacted(&state, &made.id, AgentExportFormat::Markdown, None)
            .expect("md");
    assert!(markdown.contains("Describe the diagram") && markdown.contains("Second opinion"));
    assert!(!markdown.contains("It shows a graph") && markdown.contains("- [x] done thing"));

    let json = agent_session_export_redacted(&state, &made.id, AgentExportFormat::Json, None)
        .expect("json");
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
    assert_eq!(value["messages"].as_array().unwrap().len(), 2);
}

// An export hides secrets unless the user turns redaction off.
#[test]
fn an_export_is_redacted_by_default_unless_redaction_is_disabled() {
    let state = state();
    let made = session(&state, "Keys");
    let key = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    append(
        &state,
        &message(
            &made.id,
            "u1",
            AgentRole::User,
            &format!("use {key} please"),
            1,
        ),
    );
    for format in [AgentExportFormat::Markdown, AgentExportFormat::Json] {
        let default =
            agent_session_export_redacted(&state, &made.id, format, None).expect("export");
        assert!(!default.contains(key), "{default}");
        let plain =
            agent_session_export_redacted(&state, &made.id, format, Some(false)).expect("plain");
        assert!(plain.contains(key));
    }
}

#[test]
fn an_idle_chat_rebinds_to_another_workspace_and_a_running_one_is_refused() {
    use spanbay_model::Environment;
    use spanbay_model::models::Workspace;

    use crate::agent_service::agent_session_bind_spanbay;
    let state = state();
    {
        let store = state.db().conn().unwrap();
        for (id, name) in [("ws_pay", "Payments platform"), ("ws_ops", "Ops")] {
            write(&store, |tx| {
                workspace::save_workspace(tx, &Workspace::new(id, name).expect("ws"))
            })
            .expect("save ws");
        }
        for (id, ws, name) in [
            ("env_stg", "ws_pay", "Staging"),
            ("env_prod", "ws_ops", "Production"),
        ] {
            write(&store, |tx| {
                workspace::save_environment(tx, &Environment::new(id, ws, name).expect("env"))
            })
            .expect("save env");
        }
    }
    let made = session(&state, "Bound");
    let bound = agent_session_bind_spanbay(&state, &made.id, "ws_pay", Some("env_stg".into()))
        .expect("first bind");
    assert_eq!(
        bound.spanbay_workspace_name.as_deref(),
        Some("Payments platform")
    );

    // An environment of another workspace is not part of the target workspace.
    assert!(matches!(
        agent_session_bind_spanbay(&state, &made.id, "ws_pay", Some("env_prod".into())),
        Err(AppError::NotFound { .. })
    ));
    let moved = agent_session_bind_spanbay(&state, &made.id, "ws_ops", Some("env_prod".into()))
        .expect("idle rebind");
    assert_eq!(moved.spanbay_workspace_id.as_deref(), Some("ws_ops"));
    assert_eq!(moved.spanbay_environment_id.as_deref(), Some("env_prod"));

    state
        .db()
        .write(|tx| {
            agent::insert_agent_run(tx, &run_row("live", &made.id, AgentRunStatus::Running))
        })
        .expect("run");
    let refused = agent_session_bind_spanbay(&state, &made.id, "ws_pay", None);
    assert!(
        matches!(&refused, Err(AppError::Conflict { .. }))
            && refused.as_ref().err().map(AppError::message)
                == Some("this chat is already answering"),
        "{refused:?}"
    );
    // The same pair again is a no-op even mid-run.
    agent_session_bind_spanbay(&state, &made.id, "ws_ops", Some("env_prod".into())).expect("no-op");
}

#[tokio::test]
async fn context_breakdown_reports_compact_turns_from_compaction_cut() {
    let state = state();
    let made = session(&state, "Context");
    agent_session_update(
        &state,
        &made.id,
        AgentSessionPatch {
            target: Some(spanbay_model::agent::AgentTarget::Named {
                name: "fast".into(),
            }),
            ..AgentSessionPatch::default()
        },
    )
    .expect("set target");
    for turn in 1..=2 {
        append(
            &state,
            &message(
                &made.id,
                &format!("u{turn}"),
                AgentRole::User,
                "q",
                turn * 2 - 1,
            ),
        );
        append(
            &state,
            &message(
                &made.id,
                &format!("a{turn}"),
                AgentRole::Assistant,
                "a",
                turn * 2,
            ),
        );
    }
    let within_keep = crate::agent_service::agent_context_breakdown(&state, &made.id)
        .await
        .expect("breakdown");
    assert!(!within_keep.can_compact);
    assert_eq!(within_keep.compact_turns, None);

    for turn in 3..=5 {
        append(
            &state,
            &message(
                &made.id,
                &format!("u{turn}"),
                AgentRole::User,
                "q",
                turn * 2 - 1,
            ),
        );
        append(
            &state,
            &message(
                &made.id,
                &format!("a{turn}"),
                AgentRole::Assistant,
                "a",
                turn * 2,
            ),
        );
    }
    let compactable = crate::agent_service::agent_context_breakdown(&state, &made.id)
        .await
        .expect("breakdown");
    assert!(compactable.can_compact);
    assert_eq!(compactable.compact_turns, Some(3));
}

#[test]
fn session_get_returns_interrupted_chat_runs_after_restart_and_excludes_background_roots() {
    let state = state();
    let mut main = session(&state, "Interrupted chat");
    main.target = Some(AgentTarget::Named {
        name: "p/m".to_owned(),
    });
    state
        .db()
        .write(|tx| agent::save_agent_session(tx, &main))
        .unwrap();
    let mut child = session(&state, "Child task");
    child.parent_session_id = Some(main.id.clone());
    child.target = main.target.clone();
    state
        .db()
        .write(|tx| agent::save_agent_session(tx, &child))
        .unwrap();

    let mut older_main = run_row("r_done", &main.id, AgentRunStatus::Completed);
    older_main.started_at_ms = 10;
    let mut interrupted_main = run_row("r_interrupted", &main.id, AgentRunStatus::Running);
    interrupted_main.started_at_ms = 20;
    let mut board_root = run_row("r_bg", &main.id, AgentRunStatus::Running);
    board_root.kind = AgentRunKind::Background;
    board_root.started_at_ms = 30;
    let mut child_run = run_row("r_child", &child.id, AgentRunStatus::Running);
    child_run.kind = AgentRunKind::Subagent;
    child_run.parent_run_id = Some(interrupted_main.run_id.clone());
    child_run.started_at_ms = 25;

    state
        .db()
        .write(|tx| -> Result<(), spanbay_store::StorageError> {
            for run in [&older_main, &interrupted_main, &board_root, &child_run] {
                agent::insert_agent_run(tx, run)?;
            }
            Ok(())
        })
        .unwrap();

    spanbay_agent::agent::recovery::recover_on_start(state.db(), &state.agent, 100).unwrap();

    let main_detail = get(&state, &main.id);
    assert!(main_detail.live.is_none());
    let ids: Vec<&str> = main_detail
        .runs
        .iter()
        .map(|run| run.run_id.as_str())
        .collect();
    assert_eq!(ids, ["r_interrupted", "r_done"]);
    assert_eq!(main_detail.runs[0].status, AgentRunStatus::Interrupted);
    assert_eq!(
        main_detail.runs[0].resume.as_ref().map(|r| r.state),
        Some(spanbay_model::agent::resume::ResumeState::Resumable)
    );

    let child_detail = get(&state, &child.id);
    assert_eq!(child_detail.runs.len(), 1);
    assert_eq!(child_detail.runs[0].run_id, "r_child");
    assert_eq!(child_detail.runs[0].kind, AgentRunKind::Subagent);
}

#[test]
fn bind_spanbay_rejects_chat_with_running_or_attention_board_on_shared_store() {
    use spanbay_model::agent::board::{BoardDraft, BoardStatus};

    let state = AppState::open_in_memory().unwrap();
    spanbay_app::app::workspace_create(&state, "ws_bind".into(), "Bind WS".into()).unwrap();
    let chat = session(&state, "Board chat");
    let draft: BoardDraft = serde_json::from_value(serde_json::json!({
        "title": "Board",
        "origin": "auto",
        "stages": [{"title": "S1", "tasks": [
            {"key": "t1", "title": "Task 1", "function": "researcher"}
        ]}]
    }))
    .unwrap();
    state
        .db()
        .write(|tx| {
            agent::replace_board(
                tx,
                &chat.id,
                &draft,
                spanbay_agent::agent::tools::board::CAPS,
                1,
            )
        })
        .unwrap();

    for active_status in [BoardStatus::Running, BoardStatus::Attention] {
        state
            .db()
            .write(|tx| agent::set_board_status(tx, &chat.id, active_status, 2))
            .unwrap();
        let err =
            crate::agent_service::agent_session_bind_spanbay(&state, &chat.id, "ws_bind", None)
                .unwrap_err();
        assert!(
            matches!(err, spanbay_base::error::AppError::Conflict { .. }),
            "expected Conflict for {active_status:?}, got {err:?}"
        );
    }

    state
        .db()
        .write(|tx| agent::set_board_status(tx, &chat.id, BoardStatus::Paused, 3))
        .unwrap();
    let bound = crate::agent_service::agent_session_bind_spanbay(&state, &chat.id, "ws_bind", None)
        .unwrap();
    assert_eq!(bound.spanbay_workspace_id.as_deref(), Some("ws_bind"));
}
