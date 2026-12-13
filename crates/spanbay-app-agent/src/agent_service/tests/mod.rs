//! Agent use-case tests against real stores and temp folders. The loop itself is covered by
//! `agent/runner/tests.rs` over fakes; `run.rs` here drives whole runs through `AppState` against
//! a fake upstream.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicUsize;

use serde_json::json;

use spanbay_app_state::{AppState, settings_update_impl};
use spanbay_base::error::AppError;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::mcp::McpTransportConfig;
use spanbay_model::agent::{
    AgentExportFormat, AgentMcpServer, AgentMessage, AgentMessageMeta, AgentRole, AgentSession,
    AgentSessionInput, AgentSessionPatch, AgentTarget,
};
use spanbay_model::settings::SettingsSection;
use spanbay_store::agent;

use super::{
    AgentPageRequest, agent_mcp_server_delete_impl, agent_mcp_server_list_impl,
    agent_mcp_server_save_impl, agent_session_create_impl, agent_session_delete_impl,
    agent_session_get_impl, agent_session_list_impl, agent_session_update_impl,
    agent_skill_import_impl, agent_skill_list_impl, agent_skill_remove_impl,
    agent_skill_set_enabled_impl,
};

/// A temp folder named after `label`, removed on drop.
struct TempDir(tempfile::TempDir);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("spanbay-agent-{label}-"))
            .tempdir()
            .expect("temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

fn state() -> AppState {
    AppState::open_in_memory().expect("state opens")
}

fn message(session_id: &str, id: &str, role: AgentRole, text: &str, at: i64) -> AgentMessage {
    AgentMessage {
        id: id.to_owned(),
        session_id: session_id.to_owned(),
        seq: 0,
        role,
        parts: vec![HubPart::text(text)],
        usage: None,
        model: None,
        error: None,
        run_id: None,
        partial: false,
        cost_micro_usd: 0,
        cost_currency: None,
        meta: AgentMessageMeta::default(),
        attachments: Vec::new(),
        created_at_ms: at,
    }
}

fn session(state: &AppState, title: &str) -> AgentSession {
    agent_session_create_impl(
        state,
        AgentSessionInput {
            title: Some(title.to_owned()),
            ..AgentSessionInput::default()
        },
    )
    .expect("session creates")
}

fn append(state: &AppState, message: &AgentMessage) -> AgentMessage {
    state
        .db()
        .write(|tx| agent::append_agent_message(tx, message))
        .expect("message appends")
}

fn stdio_server(name: &str) -> AgentMcpServer {
    AgentMcpServer {
        id: String::new(),
        name: name.to_owned(),
        transport: McpTransportConfig::Stdio {
            command: "some-mcp-server".to_owned(),
            args: vec!["--flag".to_owned()],
            env: BTreeMap::new(),
            env_allow: Vec::new(),
            cwd: None,
        },
        enabled: true,
        trusted: false,
        updated_at_ms: 0,
    }
}

mod ask_user;
mod attachments;
mod board;
mod changes;
mod config;
mod plan;
mod process_output;
mod queue;
mod roles;
mod run;
mod sessions;
mod streaming;
mod tasks;
mod unbound;
mod upstream;
