//! Wire shapes of the optional fields the AI runtime added (not in the frozen samples).

use serde_json::json;
use spanbay_core::agent::model::{
    AgentMessageMeta, QueuedContent, ReasoningEffort, SkillUndelivered, SkillUndeliveredReason,
};

#[test]
fn the_w1_runtime_fields_have_their_wire_shape() {
    assert_eq!(
        serde_json::to_value(SkillUndelivered {
            name: "review".to_owned(),
            reason: SkillUndeliveredReason::TooLong,
        })
        .unwrap(),
        json!({"name": "review", "reason": "too_long"})
    );
    let meta = AgentMessageMeta {
        served_model: Some("backup/m2".to_owned()),
        ..AgentMessageMeta::default()
    };
    assert_eq!(
        serde_json::to_value(&meta).unwrap()["served_model"],
        "backup/m2"
    );
    assert!(
        serde_json::to_value(AgentMessageMeta::default())
            .unwrap()
            .get("served_model")
            .is_none()
    );
    // The effort of the call lives in `meta_json`: absent when none was sent, and a row stored without it still reads.
    let meta = AgentMessageMeta {
        reasoning_effort: Some(ReasoningEffort::High),
        ..AgentMessageMeta::default()
    };
    assert_eq!(
        serde_json::to_value(&meta).unwrap()["reasoning_effort"],
        "high"
    );
    let old: AgentMessageMeta =
        serde_json::from_value(json!({"served_model": "backup/m2"})).unwrap();
    assert_eq!(old.reasoning_effort, None);
    assert!(
        serde_json::to_value(AgentMessageMeta::default())
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );
    let content: QueuedContent =
        serde_json::from_value(json!({"parts": [], "skills": ["review"]})).unwrap();
    assert_eq!(content.skills, ["review"]);
}

#[test]
fn a_file_change_names_its_folder_only_when_it_is_known() {
    let mut row: spanbay_core::agent::model::FileChange = serde_json::from_value(json!({
        "id": "fc_1", "session_id": "as_1", "run_id": "run_1", "call_id": "call_1",
        "path": "src/main.rs", "kind": "edit", "before_sha256": null, "after_sha256": null,
        "added": 1, "removed": 0, "status": "pending", "created_at_ms": 1
    }))
    .unwrap();
    assert_eq!(row.folder, None);
    assert!(serde_json::to_value(&row).unwrap().get("folder").is_none());
    row.folder = Some("/work/a".to_owned());
    assert_eq!(serde_json::to_value(&row).unwrap()["folder"], "/work/a");
}

#[test]
fn mention_context_refs_and_workspace_search_entries_have_expected_wire_shapes() {
    use spanbay_core::agent::dto::ContextRef;
    use spanbay_core::app::{WorkspaceEntryKind, WorkspaceSearchEntry};

    let file = ContextRef::File {
        path: "src/main.rs".into(),
        line_start: Some(10),
        line_end: Some(20),
    };
    assert_eq!(
        serde_json::to_value(&file).unwrap(),
        json!({"kind": "file", "path": "src/main.rs", "line_start": 10, "line_end": 20})
    );
    let file_whole: ContextRef =
        serde_json::from_value(json!({"kind": "file", "path": "README.md"})).unwrap();
    assert_eq!(
        serde_json::to_value(&file_whole).unwrap(),
        json!({"kind": "file", "path": "README.md"})
    );
    for (value, expected_kind) in [
        (ContextRef::Folder { path: "src".into() }, "folder"),
        (
            ContextRef::Environment {
                workspace_id: "ws_1".into(),
                environment_id: "env_1".into(),
            },
            "environment",
        ),
        (
            ContextRef::Flow {
                workspace_id: "ws_1".into(),
                flow_id: "fl_1".into(),
            },
            "flow",
        ),
        (
            ContextRef::MockServer {
                workspace_id: "ws_1".into(),
                mock_server_id: "mk_1".into(),
            },
            "mock_server",
        ),
        (
            ContextRef::ChatSession {
                session_id: "as_1".into(),
            },
            "chat_session",
        ),
    ] {
        let serialized = serde_json::to_value(&value).unwrap();
        assert_eq!(serialized["kind"], expected_kind);
        let roundtrip: ContextRef = serde_json::from_value(serialized).unwrap();
        assert_eq!(roundtrip, value);
    }
    let entry = WorkspaceSearchEntry {
        path: "src/app".into(),
        kind: WorkspaceEntryKind::Dir,
        size: None,
    };
    assert_eq!(
        serde_json::to_value(&entry).unwrap(),
        json!({"path": "src/app", "kind": "dir"})
    );
    let file_entry = WorkspaceSearchEntry {
        path: "src/app/main.rs".into(),
        kind: WorkspaceEntryKind::File,
        size: Some(42),
    };
    assert_eq!(
        serde_json::to_value(&file_entry).unwrap(),
        json!({"path": "src/app/main.rs", "kind": "file", "size": 42})
    );
}
