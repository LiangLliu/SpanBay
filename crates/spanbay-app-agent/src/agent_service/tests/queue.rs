//! Queue use-case tests: the messages a chat holds back behind its active run.

use spanbay_llm::llm::hub::HubImage;
use spanbay_model::agent::QueuedTurn;
use spanbay_model::agent::board::BoardMode;
use spanbay_store::agent;

use super::*;
use crate::agent_service::{
    agent_queue_add_impl, agent_queue_clear_impl, agent_queue_list_impl, agent_queue_remove_impl,
    agent_queue_update_impl, agent_session_restore_impl,
};

fn parts(text: &str) -> Vec<HubPart> {
    vec![HubPart::text(text)]
}

/// Adds behind a held-back queue (as behind a busy run), so nothing starts.
fn add(
    state: &AppState,
    session_id: &str,
    parts: Vec<HubPart>,
) -> Result<Vec<QueuedTurn>, AppError> {
    state.agent.runs.pause_queue(session_id);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(agent_queue_add_impl(
            state,
            session_id,
            parts,
            Vec::new(),
            &[],
            BoardMode::Auto,
        ))
}

fn update(
    state: &AppState,
    session_id: &str,
    id: &str,
    parts: Vec<HubPart>,
) -> Result<Vec<QueuedTurn>, AppError> {
    agent_queue_update_impl(state, session_id, id, parts, Vec::new(), &[])
}

fn texts(queue: &[QueuedTurn]) -> Vec<String> {
    queue
        .iter()
        .map(|turn| match &turn.parts[0] {
            HubPart::Text { text, .. } => text.clone(),
            other => panic!("text expected, got {other:?}"),
        })
        .collect()
}

#[test]
fn add_returns_the_queue_in_order_and_the_sixth_message_is_a_conflict() {
    let state = state();
    let chat = session(&state, "Queued");
    for i in 1..=5 {
        let queue = add(&state, &chat.id, parts(&format!("m{i}"))).expect("adds");
        assert_eq!(queue.len(), i);
        assert_eq!(
            queue.last().map(|turn| turn.ord),
            Some(u32::try_from(i - 1).expect("small"))
        );
    }
    let error = add(&state, &chat.id, parts("six")).expect_err("full");
    assert!(matches!(&error, AppError::Conflict { .. }));
    assert_eq!(error.message(), "Queue is full (5)");
    assert_eq!(
        texts(&agent_queue_list_impl(&state, &chat.id).expect("list")).len(),
        5
    );
    // Another chat has its own queue.
    let other = session(&state, "Other");
    assert_eq!(add(&state, &other.id, parts("x")).expect("adds").len(), 1);
}

#[test]
fn update_remove_and_clear_return_the_new_queue_and_report_unknown_ids() {
    let state = state();
    let chat = session(&state, "Queued");
    let other = session(&state, "Other");
    let mut queue = Vec::new();
    for text in ["a", "b", "c"] {
        queue = add(&state, &chat.id, parts(text)).expect("adds");
    }
    let foreign = add(&state, &other.id, parts("theirs")).expect("adds");

    let updated = update(&state, &chat.id, &queue[1].id, parts("B!")).expect("updates");
    assert_eq!(texts(&updated), ["a", "B!", "c"]);
    let removed = agent_queue_remove_impl(&state, &chat.id, &queue[0].id).expect("removes");
    assert_eq!(texts(&removed), ["B!", "c"]);
    assert_eq!(
        removed.iter().map(|turn| turn.ord).collect::<Vec<_>>(),
        [0, 1],
        "no gap"
    );

    for result in [
        update(&state, &chat.id, "ghost", parts("x")).map(drop),
        agent_queue_remove_impl(&state, &chat.id, "ghost").map(drop),
        // Another chat's queue item is not reachable through this chat.
        update(&state, &chat.id, &foreign[0].id, parts("x")).map(drop),
        agent_queue_remove_impl(&state, &chat.id, &foreign[0].id).map(drop),
        add(&state, "ghost", parts("x")).map(drop),
        agent_queue_list_impl(&state, "ghost").map(drop),
        agent_queue_clear_impl(&state, "ghost").map(drop),
    ] {
        assert!(
            matches!(result, Err(AppError::NotFound { .. })),
            "{result:?}"
        );
    }
    assert_eq!(
        texts(&agent_queue_list_impl(&state, &other.id).expect("list")),
        ["theirs"]
    );

    assert!(
        agent_queue_clear_impl(&state, &chat.id)
            .expect("clears")
            .is_empty()
    );
    assert!(
        agent_queue_list_impl(&state, &chat.id)
            .expect("list")
            .is_empty()
    );
}

#[test]
fn queued_content_is_validated_like_a_user_message() {
    let state = state();
    let chat = session(&state, "Queued");
    let queue = add(&state, &chat.id, parts("ok")).expect("adds");
    let inline_image = vec![HubPart::Image {
        image: HubImage::Base64 {
            media_type: "image/png".to_owned(),
            data: "AAAA".to_owned(),
        },
        detail: None,
    }];
    for bad in [vec![], parts("  "), inline_image] {
        let error = add(&state, &chat.id, bad.clone()).expect_err("rejected");
        assert!(matches!(error, AppError::Validation { .. }));
        let error = update(&state, &chat.id, &queue[0].id, bad).expect_err("rejected");
        assert!(matches!(error, AppError::Validation { .. }));
    }
    assert_eq!(
        texts(&agent_queue_list_impl(&state, &chat.id).expect("list")),
        ["ok"]
    );
    // A reference to an attachment may be queued (a missing one fails when it is sent).
    let with_ref = vec![HubPart::Image {
        image: HubImage::AttachmentRef {
            attachment_id: "att-later".to_owned(),
            media_type: "image/png".to_owned(),
        },
        detail: None,
    }];
    assert_eq!(add(&state, &chat.id, with_ref).expect("adds").len(), 2);
}

#[test]
fn a_deleted_chat_keeps_its_queue_for_restore_and_loses_it_on_purge() {
    let state = state();
    let chat = session(&state, "Queued");
    add(&state, &chat.id, parts("waiting")).expect("adds");
    agent_session_delete_impl(&state, &chat.id).expect("deletes");
    assert!(matches!(
        add(&state, &chat.id, parts("x")),
        Err(AppError::NotFound { .. })
    ));
    agent_session_restore_impl(&state, &chat.id).expect("restores");
    assert_eq!(
        texts(&agent_queue_list_impl(&state, &chat.id).expect("list")),
        ["waiting"]
    );

    agent_session_delete_impl(&state, &chat.id).expect("deletes");
    state
        .db()
        .write(|tx| agent::purge_deleted_sessions(tx, i64::MAX))
        .expect("purge");
    assert!(
        agent::list_queue(&state.db().conn().unwrap(), &chat.id)
            .expect("rows")
            .is_empty()
    );
}

#[test]
fn queued_and_edited_turns_persist_and_resolve_contexts() {
    use spanbay_agent::agent::dto::ContextRef;
    use spanbay_model::agent::AgentSessionPatch;

    use crate::agent_service::{agent_session_update_impl, run::queued_parts};

    let state = state();
    let dir = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("spanbay-qctx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("note.txt"), "queued file body\n").unwrap();

    let chat = session(&state, "QueueCtx");
    agent_session_update_impl(
        &state,
        &chat.id,
        AgentSessionPatch {
            workspace_dir: Some(dir.to_str().unwrap().to_owned()),
            ..AgentSessionPatch::default()
        },
    )
    .expect("bind workspace");
    state.agent.runs.pause_queue(&chat.id);

    let initial_ctx = vec![ContextRef::File {
        path: "note.txt".into(),
        line_start: None,
        line_end: None,
    }];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    // Context-only queued turn persists its ContextRef across list and update.
    let added = rt
        .block_on(agent_queue_add_impl(
            &state,
            &chat.id,
            Vec::new(),
            Vec::new(),
            &initial_ctx,
            BoardMode::Auto,
        ))
        .expect("add context-only turn");
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].contexts.len(), 1);

    let updated_ctx = vec![ContextRef::File {
        path: "note.txt".into(),
        line_start: Some(1),
        line_end: Some(1),
    }];
    let updated = agent_queue_update_impl(
        &state,
        &chat.id,
        &added[0].id,
        parts("check this"),
        Vec::new(),
        &updated_ctx,
    )
    .expect("update with contexts");
    assert_eq!(updated[0].contexts.len(), 1);
    let listed = agent_queue_list_impl(&state, &chat.id).expect("list");
    assert_eq!(listed[0].contexts, updated[0].contexts);

    // Resolving queued_parts reads the file via the session's bound workspace_dir.
    let content = spanbay_model::agent::QueuedContent {
        parts: listed[0].parts.clone(),
        skills: listed[0].skills.clone(),
        contexts: listed[0].contexts.clone(),
        board_mode: listed[0].board_mode,
    };
    let resolved = queued_parts(&state, &chat.id, &content).expect("resolve queued parts");
    assert!(resolved.iter().any(|part| matches!(
        part,
        HubPart::Text { text, .. } if text.contains("<context kind=\"file\"") && text.contains("queued file body")
    )));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_queued_context_ref_errors_and_requeues_without_silent_drop() {
    use spanbay_model::agent::QueuedContent;

    use crate::agent_service::run::{dispatch_next, queued_parts};

    let state = state();
    let chat = session(&state, "CorruptCtx");
    let bad_content = QueuedContent {
        parts: parts("please inspect"),
        skills: Vec::new(),
        contexts: vec![serde_json::json!({"kind": "not_a_real_context_kind"})],
        board_mode: BoardMode::Auto,
    };

    let err = queued_parts(&state, &chat.id, &bad_content).unwrap_err();
    assert!(
        matches!(err, AppError::Validation { .. }),
        "corrupt queued ContextRef must surface an error, got: {err:?}"
    );

    // Enqueue the corrupt turn directly and dispatch: it must be requeued + queue paused rather
    // than dispatched with its context silently dropped.
    state
        .db()
        .write(|tx| agent::requeue_front(tx, &chat.id, &bad_content))
        .expect("seed corrupt queued turn");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(dispatch_next(&state, &chat.id));

    let remaining = agent_queue_list_impl(&state, &chat.id).expect("list queue");
    assert_eq!(remaining.len(), 1, "turn must remain queued on corrupt ctx");
    assert_eq!(remaining[0].contexts, bad_content.contexts);
    assert!(
        state.agent.runs.queue_paused(&chat.id),
        "queue must pause instead of dropping corrupt attachment"
    );
}
