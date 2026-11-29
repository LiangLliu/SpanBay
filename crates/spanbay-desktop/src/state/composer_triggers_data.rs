//! Cheap read-only SpanBay object snapshots for `@` composer mentions (Layer 2, UI-free).
//!
//! Invoked off the UI thread once per `@` menu open and cached until the menu closes.

use std::collections::{HashMap, HashSet};

use spanbay_core::agent::dto::ContextRef;
use spanbay_core::app::{
    AppState, agent_session_list_impl, environment_list_impl, flow_list_impl, history_page_impl,
    mock_server_list_impl, mock_server_status_list_impl, request_list_impl,
};
use spanbay_core::model::history_filter::HistoryFilter;
use spanbay_core::model::settings::Language;

use crate::i18n::Tr;

use super::composer_triggers::{
    ComposerChipMeta, SpanBayObjectGroup, context_ref_cache_key, sanitize_token_field,
};

/// Upper bound on paginated history/chat rows fetched into a single `@` snapshot.
const PAGED_SNAPSHOT_MAX: usize = 2_000;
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

        let mut hist_list = Vec::new();
        let mut hist_cursor: Option<String> = None;
        while hist_list.len() < PAGED_SNAPSHOT_MAX {
            let Ok(page) = history_page_impl(
                state,
                wid.to_owned(),
                HistoryFilter::default(),
                Some(200),
                hist_cursor.take(),
            ) else {
                break;
            };
            let empty_page = page.entries.is_empty();
            for h in page.entries {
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
                hist_list.push(SpanBayObjectItem {
                    group: SpanBayObjectGroup::History,
                    name,
                    http_method: None,
                    detail,
                    meta,
                });
                if hist_list.len() >= PAGED_SNAPSHOT_MAX {
                    break;
                }
            }
            hist_cursor = page.next_cursor;
            if empty_page || hist_cursor.is_none() {
                break;
            }
        }
        by_group.insert(SpanBayObjectGroup::History, hist_list);

        if let Ok(envs) = environment_list_impl(state, wid.to_owned()) {
            let list = envs
                .into_iter()
                .map(|e| {
                    let vars = e.variables.iter().filter(|v| !v.is_secret).count();
                    let secrets = e.variables.iter().filter(|v| v.is_secret).count();
                    let detail = format!(
                        "{} · {}",
                        ch.triggers_obj_vars(vars),
                        ch.triggers_obj_secrets(secrets)
                    );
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

    let mut chat_list = Vec::new();
    let mut chat_cursor: Option<String> = None;
    while chat_list.len() < PAGED_SNAPSHOT_MAX {
        let Ok(page) = agent_session_list_impl(state, None, Some(200), chat_cursor.take()) else {
            break;
        };
        let empty_page = page.sessions.is_empty();
        for s in page.sessions {
            if s.id == exclude_session_id {
                continue;
            }
            let name = if s.title.trim().is_empty() {
                ch.triggers_obj_untitled_chat().to_owned()
            } else {
                s.title.clone()
            };
            let msg_count = usize::try_from(s.message_count.max(0)).unwrap_or(0);
            let detail = ch.triggers_obj_messages(msg_count);
            let meta = ComposerChipMeta::ChatSession {
                session_id: s.id,
                name: name.clone(),
                detail: detail.clone(),
            };
            chat_list.push(SpanBayObjectItem {
                group: SpanBayObjectGroup::Chats,
                name,
                http_method: None,
                detail,
                meta,
            });
            if chat_list.len() >= PAGED_SNAPSHOT_MAX {
                break;
            }
        }
        chat_cursor = page.next_cursor;
        if empty_page || chat_cursor.is_none() {
            break;
        }
    }
    by_group.insert(SpanBayObjectGroup::Chats, chat_list);

    CachedSpanBayObjects { by_group }
}

/// Resolves display metadata for a set of persisted [`ContextRef`]s off the UI thread
/// (used after restart when `chip_meta_cache` is cold while editing a queued turn).
#[must_use]
pub fn resolve_context_ref_metas(
    state: &AppState,
    refs: &[ContextRef],
    lang: Language,
) -> HashMap<String, ComposerChipMeta> {
    let wanted: HashSet<String> = refs.iter().filter_map(context_ref_cache_key).collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    let mut workspaces: Vec<Option<&str>> = Vec::new();
    let mut has_chat = false;
    for r in refs {
        match r {
            ContextRef::Request { workspace_id, .. }
            | ContextRef::History { workspace_id, .. }
            | ContextRef::Environment { workspace_id, .. }
            | ContextRef::Flow { workspace_id, .. }
            | ContextRef::MockServer { workspace_id, .. } => {
                if !workspaces.contains(&Some(workspace_id.as_str())) {
                    workspaces.push(Some(workspace_id.as_str()));
                }
            }
            ContextRef::ChatSession { .. } => has_chat = true,
            _ => {}
        }
    }
    if workspaces.is_empty() && has_chat {
        workspaces.push(None);
    }
    let mut out = HashMap::new();
    for ws in workspaces {
        let snap = load_spanbay_objects_snapshot(state, ws, "", lang);
        for items in snap.by_group.values() {
            for item in items {
                if let Some(key) = item
                    .meta
                    .to_context_ref()
                    .and_then(|r| context_ref_cache_key(&r))
                    && wanted.contains(&key)
                {
                    out.insert(key, item.meta.clone());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_core::app::{SaveRequestInput, request_save_impl, workspace_create_impl};
    use spanbay_core::model::ai_request::RequestMode;
    use spanbay_core::model::{AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody};

    #[test]
    fn load_spanbay_objects_snapshot_loads_beyond_old_truncation_caps() {
        let rt = crate::runtime::DesktopRuntime::open_in_memory().expect("in-memory runtime");
        workspace_create_impl(rt.state(), "ws-many".into(), "Many WS".into())
            .expect("create workspace");
        for i in 0..75usize {
            request_save_impl(
                rt.state(),
                SaveRequestInput {
                    id: format!("req-{i:03}"),
                    workspace_id: "ws-many".into(),
                    collection_id: None,
                    folder_id: None,
                    name: format!("Endpoint {i:03}"),
                    protocol: ProtocolKind::HttpRest,
                    method: HttpMethod::Get,
                    url: format!("https://api.acme.dev/v1/items/{i}"),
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
                    position: i as i64,
                    mode: RequestMode::Http,
                    ai: None,
                    examples: None,
                },
            )
            .expect("seed request");
        }

        let snap = load_spanbay_objects_snapshot(rt.state(), Some("ws-many"), "", Language::En);
        let reqs = snap
            .by_group
            .get(&SpanBayObjectGroup::Requests)
            .expect("requests group");
        assert_eq!(
            reqs.len(),
            75,
            "must not truncate requests at 60 before filtering"
        );
        assert!(reqs.iter().any(|r| r.name == "Endpoint 074"));
        rt.shutdown_blocking();
    }
}
