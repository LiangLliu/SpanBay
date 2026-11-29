//! Cheap read-only SpanBay object snapshots for `@` composer mentions (Layer 2, UI-free).
//!
//! Invoked off the UI thread once per `@` menu open and cached until the menu closes.

use std::collections::{HashMap, HashSet};

use crate::i18n::Tr;
use spanbay_core::agent::dto::ContextRef;
use spanbay_core::agent::model::AgentSessionFilter;
use spanbay_core::app::{
    AppState, agent_session_list_impl, environment_list_impl, flow_list_impl, history_page_impl,
    mock_server_list_impl, mock_server_status_list_impl, request_list_impl,
};
use spanbay_core::logging::{LogLevel, log_line};
use spanbay_core::model::history_filter::HistoryFilter;
use spanbay_core::model::settings::Language;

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
    let mut by_group: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>> = HashMap::new();
    if let Some(wid) = workspace_id {
        load_workspace_objects(
            state,
            wid,
            &[
                SpanBayObjectGroup::Requests,
                SpanBayObjectGroup::History,
                SpanBayObjectGroup::Environments,
                SpanBayObjectGroup::Flows,
                SpanBayObjectGroup::MockServers,
            ],
            lang,
            &mut by_group,
        );
    }
    let chats = load_chat_sessions(state, exclude_session_id, false, lang);
    by_group.insert(SpanBayObjectGroup::Chats, chats);
    CachedSpanBayObjects { by_group }
}

fn load_workspace_objects(
    state: &AppState,
    wid: &str,
    groups: &[SpanBayObjectGroup],
    lang: Language,
    out: &mut HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
) {
    let ch = Tr::new(lang).chat();

    if groups.contains(&SpanBayObjectGroup::Requests) {
        match request_list_impl(state, wid.to_owned()) {
            Ok(reqs) => {
                let list = reqs
                    .into_iter()
                    .map(|r| {
                        let method = format!("{:?}", r.method).to_ascii_uppercase();
                        let raw_name = sanitize_token_field(&r.name);
                        let detail = sanitize_token_field(&r.url);
                        let name = if raw_name.is_empty() {
                            detail.clone()
                        } else {
                            raw_name
                        };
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
                out.insert(SpanBayObjectGroup::Requests, list);
            }
            Err(err) => log_line(
                LogLevel::Warn,
                "triggers",
                &format!("request_list_impl({wid}) failed: {}", err.message()),
            ),
        }
    }

    if groups.contains(&SpanBayObjectGroup::History) {
        let mut hist_list = Vec::new();
        let mut hist_cursor: Option<String> = None;
        while hist_list.len() < PAGED_SNAPSHOT_MAX {
            let page = match history_page_impl(
                state,
                wid.to_owned(),
                HistoryFilter::default(),
                Some(200),
                hist_cursor.take(),
            ) {
                Ok(p) => p,
                Err(err) => {
                    log_line(
                        LogLevel::Warn,
                        "triggers",
                        &format!("history_page_impl({wid}) failed: {}", err.message()),
                    );
                    break;
                }
            };
            let empty_page = page.entries.is_empty();
            for h in page.entries {
                let method = format!("{:?}", h.method).to_ascii_uppercase();
                let clean_name = sanitize_token_field(&h.request_name);
                let clean_url = sanitize_token_field(&h.request_url);
                let target = if clean_name.is_empty() {
                    clean_url.clone()
                } else {
                    clean_name
                };
                let name = sanitize_token_field(&if h.status_code > 0 {
                    format!("{method} {target} · {}", h.status_code)
                } else {
                    format!("{method} {target}")
                });
                let detail = sanitize_token_field(&format!("{}ms · {clean_url}", h.elapsed_ms));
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
        out.insert(SpanBayObjectGroup::History, hist_list);
    }

    if groups.contains(&SpanBayObjectGroup::Environments) {
        match environment_list_impl(state, wid.to_owned()) {
            Ok(envs) => {
                let list = envs
                    .into_iter()
                    .map(|e| {
                        let name = sanitize_token_field(&e.name);
                        let vars = e.variables.iter().filter(|v| !v.is_secret).count();
                        let secrets = e.variables.iter().filter(|v| v.is_secret).count();
                        let detail = sanitize_token_field(&format!(
                            "{} · {}",
                            ch.triggers_obj_vars(vars),
                            ch.triggers_obj_secrets(secrets)
                        ));
                        let meta = ComposerChipMeta::Environment {
                            workspace_id: wid.to_owned(),
                            environment_id: e.id.clone(),
                            name: name.clone(),
                            detail: detail.clone(),
                        };
                        SpanBayObjectItem {
                            group: SpanBayObjectGroup::Environments,
                            name,
                            http_method: None,
                            detail,
                            meta,
                        }
                    })
                    .collect();
                out.insert(SpanBayObjectGroup::Environments, list);
            }
            Err(err) => log_line(
                LogLevel::Warn,
                "triggers",
                &format!("environment_list_impl({wid}) failed: {}", err.message()),
            ),
        }
    }

    if groups.contains(&SpanBayObjectGroup::Flows) {
        match flow_list_impl(state, wid.to_owned()) {
            Ok(flows) => {
                let list = flows
                    .into_iter()
                    .map(|f| {
                        let name = sanitize_token_field(&f.flow.name);
                        let detail =
                            sanitize_token_field(&ch.triggers_obj_steps(f.flow.steps.len()));
                        let meta = ComposerChipMeta::Flow {
                            workspace_id: wid.to_owned(),
                            flow_id: f.flow.id.clone(),
                            name: name.clone(),
                            detail: detail.clone(),
                        };
                        SpanBayObjectItem {
                            group: SpanBayObjectGroup::Flows,
                            name,
                            http_method: None,
                            detail,
                            meta,
                        }
                    })
                    .collect();
                out.insert(SpanBayObjectGroup::Flows, list);
            }
            Err(err) => log_line(
                LogLevel::Warn,
                "triggers",
                &format!("flow_list_impl({wid}) failed: {}", err.message()),
            ),
        }
    }

    if groups.contains(&SpanBayObjectGroup::MockServers) {
        match mock_server_list_impl(state, wid.to_owned()) {
            Ok(mocks) => {
                let statuses = match mock_server_status_list_impl(state, wid.to_owned()) {
                    Ok(s) => s,
                    Err(err) => {
                        log_line(
                            LogLevel::Warn,
                            "triggers",
                            &format!(
                                "mock_server_status_list_impl({wid}) failed: {}",
                                err.message()
                            ),
                        );
                        Vec::new()
                    }
                };
                let list = mocks
                    .into_iter()
                    .map(|m| {
                        let name = sanitize_token_field(&m.name);
                        let running = statuses.iter().any(|s| s.server_id == m.id && s.running);
                        let st = if running {
                            ch.triggers_obj_running()
                        } else {
                            ch.triggers_obj_stopped()
                        };
                        let routes = ch.triggers_obj_routes(m.routes.len());
                        let detail = sanitize_token_field(&format!(
                            "127.0.0.1:{} · {st} · {routes}",
                            m.port
                        ));
                        let meta = ComposerChipMeta::MockServer {
                            workspace_id: wid.to_owned(),
                            mock_server_id: m.id.clone(),
                            name: name.clone(),
                            detail: detail.clone(),
                        };
                        SpanBayObjectItem {
                            group: SpanBayObjectGroup::MockServers,
                            name,
                            http_method: None,
                            detail,
                            meta,
                        }
                    })
                    .collect();
                out.insert(SpanBayObjectGroup::MockServers, list);
            }
            Err(err) => log_line(
                LogLevel::Warn,
                "triggers",
                &format!("mock_server_list_impl({wid}) failed: {}", err.message()),
            ),
        }
    }
}

fn load_chat_sessions(
    state: &AppState,
    exclude_session_id: &str,
    include_archived: bool,
    lang: Language,
) -> Vec<SpanBayObjectItem> {
    let ch = Tr::new(lang).chat();
    let mut chat_list = Vec::new();
    let mut chat_cursor: Option<String> = None;
    while chat_list.len() < PAGED_SNAPSHOT_MAX {
        let filter = include_archived.then(|| AgentSessionFilter {
            include_archived: true,
            ..AgentSessionFilter::default()
        });
        let page = match agent_session_list_impl(state, filter, Some(200), chat_cursor.take()) {
            Ok(p) => p,
            Err(err) => {
                log_line(
                    LogLevel::Warn,
                    "triggers",
                    &format!("agent_session_list_impl failed: {}", err.message()),
                );
                break;
            }
        };
        let empty_page = page.sessions.is_empty();
        for s in page.sessions {
            if s.id == exclude_session_id {
                continue;
            }
            let clean_title = sanitize_token_field(&s.title);
            let name = if clean_title.is_empty() {
                ch.triggers_obj_untitled_chat().to_owned()
            } else {
                clean_title
            };
            let msg_count = usize::try_from(s.message_count.max(0)).unwrap_or(0);
            let detail = sanitize_token_field(&ch.triggers_obj_messages(msg_count));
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
    chat_list
}

/// Resolves display metadata for a set of persisted [`ContextRef`]s off the UI thread
/// (used after restart when `chip_meta_cache` is cold while editing a queued turn).
///
/// Fetches only the referenced object groups once per workspace and loads chats (including
/// archived sessions) at most once per call.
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
    let mut groups_by_ws: HashMap<&str, Vec<SpanBayObjectGroup>> = HashMap::new();
    let mut need_chats = false;
    for r in refs {
        let ws_group = match r {
            ContextRef::Request { workspace_id, .. } => {
                Some((workspace_id.as_str(), SpanBayObjectGroup::Requests))
            }
            ContextRef::History { workspace_id, .. } => {
                Some((workspace_id.as_str(), SpanBayObjectGroup::History))
            }
            ContextRef::Environment { workspace_id, .. } => {
                Some((workspace_id.as_str(), SpanBayObjectGroup::Environments))
            }
            ContextRef::Flow { workspace_id, .. } => {
                Some((workspace_id.as_str(), SpanBayObjectGroup::Flows))
            }
            ContextRef::MockServer { workspace_id, .. } => {
                Some((workspace_id.as_str(), SpanBayObjectGroup::MockServers))
            }
            ContextRef::ChatSession { .. } => {
                need_chats = true;
                None
            }
            _ => None,
        };
        if let Some((ws, group)) = ws_group {
            let entry = groups_by_ws.entry(ws).or_default();
            if !entry.contains(&group) {
                entry.push(group);
            }
        }
    }
    let mut out = HashMap::new();
    let mut collect_items = |items: Vec<SpanBayObjectItem>| {
        for item in items {
            if let Some(key) = item
                .meta
                .to_context_ref()
                .and_then(|r| context_ref_cache_key(&r))
                && wanted.contains(&key)
            {
                out.insert(key, item.meta);
            }
        }
    };
    for (ws, groups) in groups_by_ws {
        let mut by_group = HashMap::new();
        load_workspace_objects(state, ws, &groups, lang, &mut by_group);
        for items in by_group.into_values() {
            collect_items(items);
        }
    }
    if need_chats {
        collect_items(load_chat_sessions(state, "", true, lang));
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

    #[test]
    fn load_snapshot_sanitizes_control_chars_and_resolve_includes_archived_chats() {
        use spanbay_core::agent::model::{AgentSessionInput, AgentSessionPatch};
        use spanbay_core::app::{
            SaveEnvironmentInput, agent_session_create_impl, agent_session_update_impl,
            environment_save_impl, flow_save_impl, mock_server_save_impl,
        };
        use spanbay_core::model::{ExecutionHistoryEntry, Flow, MockServer, Request, WorkspaceId};

        let rt = crate::runtime::DesktopRuntime::open_in_memory().expect("in-memory runtime");
        workspace_create_impl(rt.state(), "ws-ctrl".into(), "Ctrl WS".into())
            .expect("create workspace");
        workspace_create_impl(rt.state(), "ws-other".into(), "Other WS".into())
            .expect("create second workspace");

        request_save_impl(
            rt.state(),
            SaveRequestInput {
                id: "req-ctrl".into(),
                workspace_id: "ws-ctrl".into(),
                collection_id: None,
                folder_id: None,
                name: "Refund\n\tAPI\u{2028}v1".into(),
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

        // Seed history entry with control chars in both name and URL.
        let mut req_for_hist = Request::new(
            "req-ctrl",
            "ws-ctrl",
            "Hist\r\nName",
            "https://api.acme.dev/a\tb",
        )
        .expect("request model");
        req_for_hist.method = HttpMethod::Get;
        let hist = ExecutionHistoryEntry::from_success(
            "hist-ctrl",
            &req_for_hist,
            None,
            200,
            "OK",
            "https://api.acme.dev/a\tb",
            15,
            "{}",
            2,
            1,
            "2026-11-29T00:00:00Z",
        )
        .expect("history model");
        rt.state()
            .store()
            .save_execution_history(&hist)
            .expect("save history");

        environment_save_impl(
            rt.state(),
            SaveEnvironmentInput {
                id: "env-ctrl".into(),
                workspace_id: "ws-ctrl".into(),
                name: "Prod\nEnv".into(),
                color: None,
                proxy_url: None,
                variables: Vec::new(),
                confirm_before_send: None,
                confirm_safe_methods: None,
                declared_hosts: None,
                base_revision: None,
            },
        )
        .expect("seed env");

        let flow = Flow {
            id: "flow-ctrl".into(),
            workspace_id: WorkspaceId::new("ws-ctrl").expect("ws id"),
            name: "Checkout\tFlow".into(),
            description: String::new(),
            steps: Vec::new(),
            updated_at_ms: 1,
            options: Default::default(),
        };
        flow_save_impl(rt.state(), flow).expect("seed flow");

        let mock = MockServer {
            id: "mock-ctrl".into(),
            workspace_id: WorkspaceId::new("ws-ctrl").expect("ws id"),
            name: "Billing\nMock".into(),
            port: 19091,
            endpoint_prefix: String::new(),
            latency_ms: 0,
            cors_enabled: false,
            headers: Vec::new(),
            routes: Vec::new(),
            data_buckets: Vec::new(),
            callbacks: Vec::new(),
            proxy_enabled: false,
            proxy_base_url: String::new(),
            proxy_remove_prefix: false,
            proxy_req_headers: Vec::new(),
            proxy_res_headers: Vec::new(),
            updated_at_ms: 1,
            environment_id: None,
        };
        mock_server_save_impl(rt.state(), mock).expect("seed mock");

        let live_chat = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Active\nChat\tTitle".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("seed active chat");

        let archived_chat = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Archived\nChat".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("seed archived chat");
        agent_session_update_impl(
            rt.state(),
            &archived_chat.id,
            AgentSessionPatch {
                archived: Some(true),
                ..AgentSessionPatch::default()
            },
        )
        .expect("archive chat");

        let snap = load_spanbay_objects_snapshot(rt.state(), Some("ws-ctrl"), "", Language::En);
        for items in snap.by_group.values() {
            assert!(!items.is_empty());
            for item in items {
                assert!(
                    !item
                        .name
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
                    "unsanitized control char in name {:?}",
                    item.name
                );
                assert!(
                    !item
                        .detail
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
                    "unsanitized control char in detail {:?}",
                    item.detail
                );
            }
        }
        assert!(
            snap.by_group[&SpanBayObjectGroup::Chats]
                .iter()
                .any(|c| c.name == "Active Chat Title")
        );
        assert!(
            !snap.by_group[&SpanBayObjectGroup::Chats]
                .iter()
                .any(|c| c.name == "Archived Chat"),
            "autocomplete snapshot keeps archived chats out of active list"
        );

        // resolve_context_ref_metas must resolve across workspaces AND include archived chats.
        let refs = vec![
            ContextRef::Request {
                workspace_id: "ws-ctrl".into(),
                request_id: "req-ctrl".into(),
            },
            ContextRef::Environment {
                workspace_id: "ws-ctrl".into(),
                environment_id: "env-ctrl".into(),
            },
            ContextRef::ChatSession {
                session_id: live_chat.id.clone(),
            },
            ContextRef::ChatSession {
                session_id: archived_chat.id.clone(),
            },
        ];
        let resolved = resolve_context_ref_metas(rt.state(), &refs, Language::En);
        assert_eq!(resolved.len(), 4);
        let arch_key = context_ref_cache_key(&ContextRef::ChatSession {
            session_id: archived_chat.id,
        })
        .expect("chat key");
        assert_eq!(
            resolved.get(&arch_key).map(ComposerChipMeta::base_label),
            Some("Archived Chat".to_owned())
        );
        rt.shutdown_blocking();
    }
}
