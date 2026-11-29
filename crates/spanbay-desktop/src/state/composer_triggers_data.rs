//! Cheap read-only SpanBay object snapshots for `@` composer mentions (Layer 2, UI-free).
//!
//! Invoked off the UI thread once per `@` menu open and cached until the menu closes.

use std::collections::HashMap;

use spanbay_core::app::{
    AppState, agent_session_list_impl, environment_list_impl, flow_list_impl, history_page_impl,
    mock_server_list_impl, mock_server_status_list_impl, request_list_impl,
};
use spanbay_core::model::history_filter::HistoryFilter;
use spanbay_core::model::settings::Language;

use crate::i18n::Tr;

use super::composer_triggers::{ComposerChipMeta, SpanBayObjectGroup, sanitize_token_field};

/// One cached SpanBay object entry offered under `@`.
#[derive(Debug, Clone)]
pub struct SpanBayObjectItem {
    pub group: SpanBayObjectGroup,
    pub name: String,
    pub http_method: Option<String>,
    pub detail: String,
    pub meta: ComposerChipMeta,
}

/// Cached SpanBay lists loaded once per `@` menu open.
#[derive(Debug, Clone, Default)]
pub struct CachedSpanBayObjects {
    pub by_group: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
}

/// Collects cheap summaries of requests, history, environments, flows, mock servers, and chats
/// from SQLite for the `@` autocomplete menu. Must be called off the UI thread.
#[must_use]
pub fn load_spanbay_objects_snapshot(
    state: &AppState,
    workspace_id: Option<&str>,
    exclude_session_id: &str,
    lang: Language,
) -> CachedSpanBayObjects {
    let ch = Tr::new(lang).chat();
    let mut by_group: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>> = HashMap::new();

    if let Some(wid) = workspace_id {
        if let Ok(reqs) = request_list_impl(state, wid.to_owned()) {
            let list = reqs
                .into_iter()
                .take(60)
                .map(|r| {
                    let method = format!("{:?}", r.method).to_ascii_uppercase();
                    let name = if r.name.trim().is_empty() {
                        r.url.clone()
                    } else {
                        r.name.clone()
                    };
                    let detail = sanitize_token_field(&r.url);
                    let meta = ComposerChipMeta::Request {
                        workspace_id: wid.to_owned(),
                        request_id: r.id.as_str().to_owned(),
                        method: method.clone(),
                        name: name.clone(),
                        detail: detail.clone(),
                    };
                    SpanBayObjectItem {
                        group: SpanBayObjectGroup::Requests,
                        name,
                        http_method: Some(method),
                        detail,
                        meta,
                    }
                })
                .collect();
            by_group.insert(SpanBayObjectGroup::Requests, list);
        }

        if let Ok(page) = history_page_impl(
            state,
            wid.to_owned(),
            HistoryFilter::default(),
            Some(40),
            None,
        ) {
            let list = page
                .entries
                .into_iter()
                .map(|h| {
                    let method = format!("{:?}", h.method).to_ascii_uppercase();
                    let target = if h.request_name.trim().is_empty() {
                        h.request_url.clone()
                    } else {
                        h.request_name.clone()
                    };
                    let name = if h.status_code > 0 {
                        format!("{method} {target} · {}", h.status_code)
                    } else {
                        format!("{method} {target}")
                    };
                    let detail = format!("{}ms · {}", h.elapsed_ms, h.request_url);
                    let meta = ComposerChipMeta::History {
                        workspace_id: wid.to_owned(),
                        history_id: h.id.as_str().to_owned(),
                        name: name.clone(),
                        detail: detail.clone(),
                    };
                    SpanBayObjectItem {
                        group: SpanBayObjectGroup::History,
                        name,
                        http_method: None,
                        detail,
                        meta,
                    }
                })
                .collect();
            by_group.insert(SpanBayObjectGroup::History, list);
        }

        if let Ok(envs) = environment_list_impl(state, wid.to_owned()) {
            let list = envs
                .into_iter()
                .map(|e| {
                    let vars = e.variables.iter().filter(|v| !v.is_secret).count();
                    let secrets = e.variables.iter().filter(|v| v.is_secret).count();
                    let detail = ch.triggers_obj_vars_secrets(vars, secrets);
                    let meta = ComposerChipMeta::Environment {
                        workspace_id: wid.to_owned(),
                        environment_id: e.id.clone(),
                        name: e.name.clone(),
                        detail: detail.clone(),
                    };
                    SpanBayObjectItem {
                        group: SpanBayObjectGroup::Environments,
                        name: e.name,
                        http_method: None,
                        detail,
                        meta,
                    }
                })
                .collect();
            by_group.insert(SpanBayObjectGroup::Environments, list);
        }

        if let Ok(flows) = flow_list_impl(state, wid.to_owned()) {
            let list = flows
                .into_iter()
                .take(40)
                .map(|f| {
                    let detail = ch.triggers_obj_steps(f.flow.steps.len());
                    let meta = ComposerChipMeta::Flow {
                        workspace_id: wid.to_owned(),
                        flow_id: f.flow.id.clone(),
                        name: f.flow.name.clone(),
                        detail: detail.clone(),
                    };
                    SpanBayObjectItem {
                        group: SpanBayObjectGroup::Flows,
                        name: f.flow.name,
                        http_method: None,
                        detail,
                        meta,
                    }
                })
                .collect();
            by_group.insert(SpanBayObjectGroup::Flows, list);
        }

        if let Ok(mocks) = mock_server_list_impl(state, wid.to_owned()) {
            let statuses = mock_server_status_list_impl(state, wid.to_owned()).unwrap_or_default();
            let list = mocks
                .into_iter()
                .take(40)
                .map(|m| {
                    let running = statuses.iter().any(|s| s.server_id == m.id && s.running);
                    let st = if running {
                        ch.triggers_obj_running()
                    } else {
                        ch.triggers_obj_stopped()
                    };
                    let routes = ch.triggers_obj_routes(m.routes.len());
                    let detail = format!("127.0.0.1:{} · {st} · {routes}", m.port);
                    let meta = ComposerChipMeta::MockServer {
                        workspace_id: wid.to_owned(),
                        mock_server_id: m.id.clone(),
                        name: m.name.clone(),
                        detail: detail.clone(),
                    };
                    SpanBayObjectItem {
                        group: SpanBayObjectGroup::MockServers,
                        name: m.name,
                        http_method: None,
                        detail,
                        meta,
                    }
                })
                .collect();
            by_group.insert(SpanBayObjectGroup::MockServers, list);
        }
    }

    if let Ok(page) = agent_session_list_impl(state, None, Some(40), None) {
        let list = page
            .sessions
            .into_iter()
            .filter(|s| s.id != exclude_session_id)
            .map(|s| {
                let name = if s.title.trim().is_empty() {
                    ch.triggers_obj_untitled_chat().to_owned()
                } else {
                    s.title.clone()
                };
                let detail = ch.triggers_obj_messages(s.message_count.max(0));
                let meta = ComposerChipMeta::ChatSession {
                    session_id: s.id,
                    name: name.clone(),
                    detail: detail.clone(),
                };
                SpanBayObjectItem {
                    group: SpanBayObjectGroup::Chats,
                    name,
                    http_method: None,
                    detail,
                    meta,
                }
            })
            .collect();
        by_group.insert(SpanBayObjectGroup::Chats, list);
    }

    CachedSpanBayObjects { by_group }
}
