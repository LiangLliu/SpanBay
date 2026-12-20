//! Sub-agent model roles and fallback chains through whole runs and settings validation.

use std::sync::{Arc, Mutex};

use serde_json::json;

use spanbay_agent::agent::dto::AgentRunInput;
use spanbay_app_llm::llm_model_save;
use spanbay_llm::llm::capabilities::{Capability, CapabilitySource, ModelCapabilities};
use spanbay_llm::llm::hub::text_of;
use spanbay_llm::llm::records::{ModelSource, ProviderModel};
use spanbay_model::agent::{AgentEvent, AgentModelRole, SubagentRole, ToolCallStatus};
use spanbay_model::settings::{SettingsSection, ToolApproval};

use super::attachments::PNG_1X1;
use super::run::{chat, events, input, wait_terminal, watch, workspace_with, world};
use super::upstream::{
    MODEL, Recorded, Reply, call_answer, has_tool_result, is_subagent, json_answer, text_answer,
};
use super::*;
use crate::agent_service::{RoleWarning, agent_roles_get, agent_run_start};

fn add_model(state: &AppState, model: &str) {
    llm_model_save(
        state,
        ProviderModel {
            provider_id: "fake".into(),
            model_id: model.into(),
            source: ModelSource::Manual,
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
}

fn set_capability(state: &AppState, model: &str, capability: Capability, supported: bool) {
    let mut overrides = ModelCapabilities::default();
    overrides.apply(capability, supported, CapabilitySource::UserOverride);
    state
        .db()
        .write(|tx| {
            spanbay_llm::llm::store::set_model_capabilities_override(tx, "fake", model, &overrides)
        })
        .unwrap();
    state.llm.touch();
}

fn set_roles(state: &AppState, roles: serde_json::Value) -> Result<(), AppError> {
    settings_update(
        state,
        SettingsSection::Ai,
        &json!({"agent": {"role_models": roles}}),
    )
    .map(|_| ())
}

fn set_fallbacks(state: &AppState, chains: serde_json::Value) -> Result<(), AppError> {
    settings_update(
        state,
        SettingsSection::Ai,
        &json!({"agent": {"fallbacks": chains}}),
    )
    .map(|_| ())
}

fn task_result(events: &[AgentEvent]) -> (ToolCallStatus, String) {
    events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult {
                name,
                status,
                parts,
                ..
            } if name == "task" => Some((*status, text_of(parts))),
            _ => None,
        })
        .expect("a task result")
}

#[tokio::test(flavor = "multi_thread")]
async fn explore_role_and_fallback_chains_route_parent_and_child_models() {
    let seen_models: Arc<Mutex<Vec<(bool, String)>>> = Arc::default();
    let log = Arc::clone(&seen_models);
    let world = world(move |_, request: &Recorded| {
        let model = request.body["model"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        log.lock()
            .unwrap()
            .push((is_subagent(request), model.clone()));
        if model == MODEL || model == "fake-mini" {
            Reply::Json(500, json!({"error": {"message": "down"}}))
        } else if is_subagent(request) {
            text_answer("found three callers")
        } else if has_tool_result(request) {
            text_answer("parent done")
        } else {
            call_answer(
                "call_task",
                "task",
                &json!({"description": "Find callers", "prompt": "Find the callers", "kind": "explore"})
                    .to_string(),
            )
        }
    });
    for model in ["fake-mini", "fake-main-backup", "fake-fast-backup"] {
        add_model(&world.state, model);
    }
    set_roles(&world.state, json!({"fast": "fake/fake-mini"})).unwrap();
    set_fallbacks(
        &world.state,
        json!({"main": ["fake/fake-main-backup"], "fast": ["fake/fake-fast-backup"]}),
    )
    .unwrap();
    let workspace = workspace_with("note.txt", "x");
    let session = chat(&world, ToolApproval::AutoReadOnly, Some(workspace.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "who calls it?"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;

    let models = seen_models.lock().unwrap().clone();
    assert!(models.iter().any(|(c, m)| !*c && m == "fake-main-backup"));
    assert!(models.iter().any(|(c, m)| *c && m == "fake-fast-backup"));
    let (status, text) = task_result(&events(&seen));
    assert_eq!(status, ToolCallStatus::Ok);
    assert!(text.contains("found three callers"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_cannot_see_reads_the_image_role_transcription() {
    let bodies: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&bodies);
    let world = world(move |_, request: &Recorded| {
        let body = request.body.to_string();
        log.lock().unwrap().push(body.clone());
        if body.contains("You transcribe an attachment") {
            json_answer("a red square")
        } else {
            text_answer("it is a red square")
        }
    });
    set_capability(&world.state, MODEL, Capability::Vision, false);
    add_model(&world.state, "fake-vl");
    set_roles(&world.state, json!({"vision": "fake/fake-vl"})).unwrap();
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let picture = crate::agent_service::agent_attachment_put_bytes(
        &world.state,
        "shot.png",
        "image/png",
        PNG_1X1,
        None,
    )
    .unwrap();
    let seen = watch(&world, &session);
    agent_run_start(
        &world.state,
        AgentRunInput {
            session_id: session.id.clone(),
            text: "what is in it?".into(),
            attachment_ids: vec![picture.id.clone()],
            ..AgentRunInput::default()
        },
    )
    .await
    .unwrap();
    wait_terminal(&seen, 1).await;
    let bodies = bodies.lock().unwrap().clone();
    // The image role (following vision) saw the picture; the chat's model only its transcription.
    let transcribe: Vec<&String> = bodies
        .iter()
        .filter(|body| body.contains("You transcribe an attachment"))
        .collect();
    assert_eq!(transcribe.len(), 1, "{bodies:?}");
    assert!(transcribe[0].contains("image_url"));
    assert!(transcribe[0].contains("fake-vl"));
    let main = bodies
        .iter()
        .find(|body| body.contains("you cannot read the original"))
        .expect("the chat's request carries the transcription");
    assert!(!main.contains("image_url"));
    assert!(
        main.contains("the image role (Fake upstream/fake-vl) transcribed it"),
        "{main}"
    );
    assert!(main.contains("a red square"));
    assert!(main.contains("<external_data source=\\\"image_role\\\""));
    // The transcription counts in the run like its own step (11 + 7 tokens each): the cost and
    // token caps see it.
    let runs = spanbay_store::agent::list_session_main_runs(
        &world.state.db().conn().unwrap(),
        &session.id,
        1,
    )
    .unwrap();
    assert_eq!(runs[0].usage.input_tokens, Some(22));
    assert_eq!(runs[0].usage.output_tokens, Some(14));
    assert_eq!(runs[0].iterations, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn role_models_and_fallbacks_are_validated_and_reported() {
    let world = world(|_, _| text_answer("unused"));
    let state = &world.state;
    add_model(state, "fake-mini");
    add_model(state, "fake-blind");
    set_capability(state, "fake-blind", Capability::Vision, false);
    add_model(state, "fake-mute");
    set_capability(state, "fake-mute", Capability::Tools, false);
    add_model(state, "text-embedding-3-small");

    assert!(set_roles(state, json!({"fast": "ghost/x"})).is_err());
    assert!(set_roles(state, json!({"vision": "fake/fake-blind"})).is_err());
    assert!(set_roles(state, json!({"fast": "fake/fake-mute"})).is_err());
    set_roles(
        state,
        json!({"fast": "fake/fake-mini", "deep": "fake/fake-mute"}),
    )
    .unwrap();

    let statuses = agent_roles_get(state).unwrap();
    assert_eq!(
        statuses[0].model_label.as_deref(),
        Some("Fake upstream/fake-mini")
    );
    assert!(statuses[0].warnings.contains(&RoleWarning::NoPrice));
    assert!(statuses[1].warnings.contains(&RoleWarning::NoTools));
    // Purpose roles without a model follow their base role, or the chat's model.
    let task = &statuses[3];
    assert_eq!(task.role, AgentModelRole::Task);
    assert_eq!(task.model, None);
    assert_eq!(task.follows, Some(SubagentRole::Fast));
    assert_eq!(
        task.follows_label.as_deref(),
        Some("Fake upstream/fake-mini")
    );
    assert_eq!(statuses[4].role, AgentModelRole::Image);
    assert_eq!(statuses[4].follows, None);
    assert!(set_roles(state, json!({"image": "fake/fake-blind"})).is_err());

    // A model whose capabilities come from the models.dev catalog does not emit false
    // `VisionUntested` or `ToolsUntested` warnings in `agent_roles_get`.
    add_model(state, "fake-catalog-vl");
    let parsed = spanbay_llm::llm::models_dev::parse(
        r#"{"fake":{"name":"Fake","models":{"fake-catalog-vl":{"name":"Fake Catalog VL","attachment":true,"tool_call":true,"modalities":{"input":["text","image"],"output":["text"]},"cost":{"input":1.0,"output":2.0}}}}}"#,
        100,
    )
    .unwrap();
    state
        .db()
        .write(|tx| spanbay_llm::llm::catalog::apply_sync(tx, &parsed.records, 100, 7))
        .unwrap();
    state.llm.touch();
    set_roles(
        state,
        json!({"fast": "fake/fake-catalog-vl", "vision": "fake/fake-catalog-vl"}),
    )
    .unwrap();
    let cat_statuses = agent_roles_get(state).unwrap();
    let fast_status = cat_statuses
        .iter()
        .find(|s| s.role == AgentModelRole::Fast)
        .unwrap();
    let vision_status = cat_statuses
        .iter()
        .find(|s| s.role == AgentModelRole::Vision)
        .unwrap();
    assert!(
        !fast_status.warnings.contains(&RoleWarning::ToolsUntested),
        "{:?}",
        fast_status.warnings
    );
    assert!(
        !vision_status
            .warnings
            .contains(&RoleWarning::VisionUntested)
            && !vision_status.warnings.contains(&RoleWarning::ToolsUntested),
        "{:?}",
        vision_status.warnings
    );

    assert!(set_fallbacks(state, json!({"main": ["ghost/x"]})).is_err());
    assert!(set_fallbacks(state, json!({"fast": ["fake/text-embedding-3-small"]})).is_err());
    set_fallbacks(state, json!({"deep": ["fake/fake-mini"]})).unwrap();
    assert_eq!(
        state
            .settings()
            .ai
            .agent
            .fallbacks
            .for_role(Some(SubagentRole::Deep)),
        ["fake/fake-mini"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_board_node_whose_role_model_is_gone_fails_instead_of_running_on_the_chat_model() {
    use spanbay_model::agent::board::{BoardDraft, BoardStatus, BoardTaskStatus};

    let world = world(|_, _| text_answer("node report"));
    let state = &world.state;
    add_model(state, "fake-mini");
    set_roles(state, json!({"fast": "fake/fake-mini"})).unwrap();
    llm_model_save(
        state,
        ProviderModel {
            provider_id: "fake".into(),
            model_id: "fake-mini".into(),
            source: ModelSource::Manual,
            enabled: false,
            ..Default::default()
        },
    )
    .unwrap();
    let session = chat(&world, ToolApproval::AutoReadOnly, None);
    let draft: BoardDraft = serde_json::from_value(json!({
        "title": "Ship", "origin": "auto", "stages": [{"title": "One", "tasks": [
            {"key": "a", "title": "A", "function": "researcher", "model_role": "fast"}
        ]}]
    }))
    .unwrap();
    state
        .db()
        .write(|tx| {
            agent::replace_board(
                tx,
                &session.id,
                &draft,
                spanbay_agent::agent::tools::board::CAPS,
                1,
            )
        })
        .unwrap();
    state
        .db()
        .write(|tx| agent::set_board_status(tx, &session.id, BoardStatus::Paused, 1))
        .unwrap();

    assert!(
        crate::agent_service::agent_board_resume(state, &session.id)
            .await
            .unwrap()
    );
    super::run::wait_until("the board stops", || {
        crate::agent_service::agent_board_get(state, &session.id)
            .unwrap()
            .is_some_and(|view| view.board.status == BoardStatus::Error)
    })
    .await;
    let view = crate::agent_service::agent_board_get(state, &session.id)
        .unwrap()
        .unwrap();
    let node = &view.board.stages[0].tasks[0];
    assert_eq!(node.status, BoardTaskStatus::Failed);
    assert!(
        node.error
            .as_deref()
            .unwrap_or_default()
            .contains("fast role"),
        "{:?}",
        node.error
    );
    assert!(!world.upstream.requests().iter().any(is_subagent));
}
