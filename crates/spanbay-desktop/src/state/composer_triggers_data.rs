//! Cheap read-only SpanBay object snapshots for `@` composer mentions (Layer 2, UI-free).
//!
//! Invoked off the UI thread once per `@` menu open and cached until the menu closes.

use std::collections::{HashMap, HashSet};

use spanbay_core::agent::dto::ContextRef;
use spanbay_core::app::{
    AppState, agent_session_list_impl, environment_list_impl, flow_list_impl, history_page_impl,
    mock_server_list_impl, mock_server_status_list_impl, request_list_impl,
};
use spanbay_core::logging::{LogLevel, log_line};
use spanbay_core::model::HttpMethod;
use spanbay_core::model::agent::AgentSessionFilter;
use spanbay_core::model::history_filter::HistoryFilter;
use spanbay_core::model::settings::Language;

use crate::i18n::Tr;

use super::composer_triggers::{
    ComposerChipMeta, SpanBayObjectGroup, context_ref_cache_key, sanitize_token_field,
};

/// Upper bound on paginated history rows fetched into a single `@` first-screen snapshot (1 page).
const HISTORY_SNAPSHOT_MAX: usize = 100;
/// Upper bound on paginated chat rows fetched into a single `@` first-screen snapshot (1 page).
const CHAT_SNAPSHOT_MAX: usize = 200;
/// Upper bound used by cold-cache queued-turn hydration (`resolve_context_ref_metas`).
const RESOLVE_FALLBACK_MAX: usize = 2_000;

#[derive(Debug, Clone)]
pub struct SpanBayObjectItem {
    pub group: SpanBayObjectGroup,
    pub name: String,
    pub http_method: Option<HttpMethod>,
    pub detail: String,
    pub meta: ComposerChipMeta,
}

fn object_item(
    group: SpanBayObjectGroup,
    name: String,
    detail: String,
    meta: ComposerChipMeta,
) -> SpanBayObjectItem {
    SpanBayObjectItem {
        group,
        name,
        http_method: None,
        detail,
        meta,
    }
}

/// Cached SpanBay lists loaded once per `@` menu open, plus an optional server-side search
/// overlay for truncated History/Chats lists when the user types a non-empty query.
#[derive(Debug, Clone, Default)]
pub struct CachedSpanBayObjects {
    pub by_group: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
    /// `true` when workspace history has more rows beyond the initial 100-row snapshot.
    pub history_truncated: bool,
    /// `true` when active chats have more rows beyond the initial 200-row snapshot.
    pub chats_truncated: bool,
    /// Server-side filtered hits for the active non-empty `@` query (cleared on empty query).
    pub search_overlay: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
}

impl CachedSpanBayObjects {
    /// Returns `(need_history_search, need_chats_search)` for the given category filter and query.
    #[must_use]
    pub fn needs_server_search(
        &self,
        cat_filter: Option<SpanBayObjectGroup>,
        query: &str,
    ) -> (bool, bool) {
        if query.trim().is_empty() {
            return (false, false);
        }
        let need_history = self.history_truncated
            && matches!(cat_filter, None | Some(SpanBayObjectGroup::History));
        let need_chats =
            self.chats_truncated && matches!(cat_filter, None | Some(SpanBayObjectGroup::Chats));
        (need_history, need_chats)
    }

    /// Replaces the transient server-side search overlay.
    pub fn set_search_overlay(
        &mut self,
        hits: HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
    ) {
        self.search_overlay = hits;
    }

    /// Clears any transient server-side search overlay so empty-query lists stay recent-only.
    pub fn clear_search_overlay(&mut self) {
        self.search_overlay.clear();
    }

    /// Returns items for `group`, appending deduplicated `search_overlay` hits when `query` is
    /// non-empty.
    #[must_use]
    pub fn items_for_group(
        &self,
        group: SpanBayObjectGroup,
        query: &str,
    ) -> Vec<&SpanBayObjectItem> {
        let base = self.by_group.get(&group).map_or(&[][..], Vec::as_slice);
        let extra = (!query.is_empty())
            .then(|| self.search_overlay.get(&group))
            .flatten()
            .map_or(&[][..], Vec::as_slice);
        if extra.is_empty() {
            return base.iter().collect();
        }
        let key_of = |it: &SpanBayObjectItem| {
            it.meta
                .to_context_ref()
                .and_then(|r| context_ref_cache_key(&r))
        };
        let mut seen: HashSet<String> = base.iter().filter_map(key_of).collect();
        let mut out: Vec<&SpanBayObjectItem> = Vec::with_capacity(base.len() + extra.len());
        out.extend(base.iter());
        out.extend(
            extra
                .iter()
                .filter(|it| key_of(it).is_none_or(|k| seen.insert(k))),
        );
        out
    }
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
    let mut history_truncated = false;
    if let Some(wid) = workspace_id {
        history_truncated = load_workspace_objects(
            state,
            wid,
            &[
                SpanBayObjectGroup::Requests,
                SpanBayObjectGroup::History,
                SpanBayObjectGroup::Environments,
                SpanBayObjectGroup::Flows,
                SpanBayObjectGroup::MockServers,
            ],
            HISTORY_SNAPSHOT_MAX,
            lang,
            &mut by_group,
        );
    }
    let (chats, chats_truncated) = load_chat_sessions(
        state,
        exclude_session_id,
        false,
        None,
        CHAT_SNAPSHOT_MAX,
        lang,
    );
    by_group.insert(SpanBayObjectGroup::Chats, chats);
    CachedSpanBayObjects {
        by_group,
        history_truncated,
        chats_truncated,
        search_overlay: HashMap::new(),
    }
}

/// Server-side filtered search for `@` History and Chats when the initial first-screen snapshot
/// was truncated and the user typed a non-empty query. Must be called off the UI thread.
#[must_use]
pub fn search_spanbay_objects(
    state: &AppState,
    workspace_id: Option<&str>,
    exclude_session_id: &str,
    query: &str,
    include_history: bool,
    include_chats: bool,
    lang: Language,
) -> HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    if include_history && let Some(wid) = workspace_id {
        let (items, _) = load_history_items(state, wid, Some(trimmed), HISTORY_SNAPSHOT_MAX);
        if !items.is_empty() {
            out.insert(SpanBayObjectGroup::History, items);
        }
    }
    if include_chats {
        let (items, _) = load_chat_sessions(
            state,
            exclude_session_id,
            false,
            Some(trimmed),
            CHAT_SNAPSHOT_MAX,
            lang,
        );
        if !items.is_empty() {
            out.insert(SpanBayObjectGroup::Chats, items);
        }
    }
    out
}

fn load_history_items(
    state: &AppState,
    wid: &str,
    query: Option<&str>,
    max_items: usize,
) -> (Vec<SpanBayObjectItem>, bool) {
    let mut hist_list = Vec::new();
    let mut hist_cursor: Option<String> = None;
    let mut truncated = false;
    while hist_list.len() < max_items {
        let mut filter = HistoryFilter::default();
        if let Some(q) = query {
            filter.query = q.to_owned();
        }
        let page_limit = (max_items - hist_list.len()).min(200) as u32;
        let Ok(page) = history_page_impl(
            state,
            wid.to_owned(),
            filter,
            Some(page_limit),
            hist_cursor.take(),
        )
        .inspect_err(|err| {
            log_line(
                LogLevel::Warn,
                "triggers",
                &format!("history_page_impl({wid}) failed: {}", err.message()),
            )
        }) else {
            break;
        };
        let empty_page = page.entries.is_empty();
        let mut dropped_tail = false;
        for h in page.entries {
            if hist_list.len() >= max_items {
                dropped_tail = true;
                break;
            }
            let method = h.method.as_str();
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
            hist_list.push(object_item(SpanBayObjectGroup::History, name, detail, meta));
        }
        hist_cursor = page.next_cursor;
        if hist_list.len() >= max_items {
            truncated = dropped_tail || hist_cursor.is_some();
            break;
        }
        if empty_page || hist_cursor.is_none() {
            break;
        }
    }
    (hist_list, truncated)
}

fn load_workspace_objects(
    state: &AppState,
    wid: &str,
    groups: &[SpanBayObjectGroup],
    history_max: usize,
    lang: Language,
    out: &mut HashMap<SpanBayObjectGroup, Vec<SpanBayObjectItem>>,
) -> bool {
    let ch = Tr::new(lang).chat();

    if groups.contains(&SpanBayObjectGroup::Requests) {
        match request_list_impl(state, wid.to_owned()) {
            Ok(reqs) => {
                let list = reqs
                    .into_iter()
                    .map(|r| {
                        let method = r.method;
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
                            method: method.as_str().to_owned(),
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

    let mut history_truncated = false;
    if groups.contains(&SpanBayObjectGroup::History) {
        let (hist_list, truncated) = load_history_items(state, wid, None, history_max);
        history_truncated = truncated;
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
                        object_item(SpanBayObjectGroup::Environments, name, detail, meta)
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
                        object_item(SpanBayObjectGroup::Flows, name, detail, meta)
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
                let statuses = mock_server_status_list_impl(state, wid.to_owned())
                    .inspect_err(|err| {
                        log_line(
                            LogLevel::Warn,
                            "triggers",
                            &format!(
                                "mock_server_status_list_impl({wid}) failed: {}",
                                err.message()
                            ),
                        );
                    })
                    .unwrap_or_default();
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
                        let detail = sanitize_token_field(&format!(
                            "127.0.0.1:{} · {st} · {}",
                            m.port,
                            ch.triggers_obj_routes(m.routes.len())
                        ));
                        let meta = ComposerChipMeta::MockServer {
                            workspace_id: wid.to_owned(),
                            mock_server_id: m.id.clone(),
                            name: name.clone(),
                            detail: detail.clone(),
                        };
                        object_item(SpanBayObjectGroup::MockServers, name, detail, meta)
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
    history_truncated
}

fn load_chat_sessions(
    state: &AppState,
    exclude_session_id: &str,
    include_archived: bool,
    query: Option<&str>,
    max_items: usize,
    lang: Language,
) -> (Vec<SpanBayObjectItem>, bool) {
    let ch = Tr::new(lang).chat();
    let mut chat_list = Vec::new();
    let mut chat_cursor: Option<String> = None;
    let mut truncated = false;
    while chat_list.len() < max_items {
        let filter = (include_archived || query.is_some()).then(|| AgentSessionFilter {
            include_archived,
            query: query.map(str::to_owned),
            ..AgentSessionFilter::default()
        });
        let page_limit = (max_items - chat_list.len()).min(200) as u32;
        let Ok(page) = agent_session_list_impl(state, filter, Some(page_limit), chat_cursor.take())
            .inspect_err(|err| {
                log_line(
                    LogLevel::Warn,
                    "triggers",
                    &format!("agent_session_list_impl failed: {}", err.message()),
                );
            })
        else {
            break;
        };
        let empty_page = page.sessions.is_empty();
        let mut dropped_tail = false;
        for s in page.sessions {
            if s.id == exclude_session_id {
                continue;
            }
            if chat_list.len() >= max_items {
                dropped_tail = true;
                break;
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
            chat_list.push(object_item(SpanBayObjectGroup::Chats, name, detail, meta));
        }
        chat_cursor = page.next_cursor;
        if chat_list.len() >= max_items {
            truncated = dropped_tail || chat_cursor.is_some();
            break;
        }
        if empty_page || chat_cursor.is_none() {
            break;
        }
    }
    (chat_list, truncated)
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
        let _ = load_workspace_objects(
            state,
            ws,
            &groups,
            RESOLVE_FALLBACK_MAX,
            lang,
            &mut by_group,
        );
        for items in by_group.into_values() {
            collect_items(items);
        }
    }
    if need_chats {
        let (chats, _) = load_chat_sessions(state, "", true, None, RESOLVE_FALLBACK_MAX, lang);
        collect_items(chats);
    }
    out
}

#[cfg(test)]
mod tests {
    use spanbay_core::app::{SaveRequestInput, request_save_impl, workspace_create_impl};
    use spanbay_core::model::ai_request::RequestMode;
    use spanbay_core::model::{AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody};

    use super::*;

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
        use spanbay_core::app::{
            SaveEnvironmentInput, agent_session_create_impl, agent_session_update_impl,
            environment_save_impl, flow_save_impl, mock_server_save_impl,
        };
        use spanbay_core::model::agent::{AgentSessionInput, AgentSessionPatch};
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
            .db()
            .write(|tx| {
                spanbay_core::store::workspace::save_execution_history(
                    tx,
                    &hist,
                    spanbay_core::store::workspace::HISTORY_RETENTION_PER_WORKSPACE,
                )
            })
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

    #[test]
    fn truncated_history_and_chat_snapshots_remain_searchable_via_server_search() {
        use spanbay_core::app::agent_session_create_impl;
        use spanbay_core::model::agent::AgentSessionInput;
        use spanbay_core::model::{ExecutionHistoryEntry, Request};

        use super::super::composer_triggers_at::{RankAtInput, rank_at_groups};

        let rt = crate::runtime::DesktopRuntime::open_in_memory().expect("in-memory runtime");
        workspace_create_impl(rt.state(), "ws-trunc".into(), "Trunc WS".into())
            .expect("create workspace");

        request_save_impl(
            rt.state(),
            SaveRequestInput {
                id: "req-h".into(),
                workspace_id: "ws-trunc".into(),
                collection_id: None,
                folder_id: None,
                name: "History Seed".into(),
                protocol: ProtocolKind::HttpRest,
                method: HttpMethod::Get,
                url: "https://api.acme.dev/v1/ping".into(),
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

        // Seed 115 history entries; the oldest one carries the unique needle beyond the 100-row cap.
        {
            let store = rt.state().db().conn().expect("conn");
            for i in 0..115_u32 {
                let (name, url) = if i == 0 {
                    ("Legacy Billing", "https://api.acme.dev/v1/legacy-billing")
                } else {
                    ("Recent Ping", "https://api.acme.dev/v1/ping")
                };
                let mut req = Request::new("req-h", "ws-trunc", name, url).expect("request model");
                req.method = HttpMethod::Get;
                let ts = format!("2026-11-29T00:{:02}:{:02}Z", i / 60, i % 60);
                let hist = ExecutionHistoryEntry::from_success(
                    format!("hist-{i:04}"),
                    &req,
                    None,
                    200,
                    "OK",
                    url,
                    10,
                    "{}",
                    2,
                    1,
                    &ts,
                )
                .expect("history model");
                spanbay_core::store::write(&store, |tx| {
                    spanbay_core::store::workspace::save_execution_history(
                        tx,
                        &hist,
                        spanbay_core::store::workspace::HISTORY_RETENTION_PER_WORKSPACE,
                    )
                })
                .expect("save history");
            }
        }

        // Seed 205 active chat sessions; the oldest one carries the unique needle beyond the 200-row cap.
        {
            let conn = rt.state().db().conn().expect("conn");
            conn.execute_batch("BEGIN").expect("begin");
            for i in 0..205_i64 {
                let title = if i == 0 {
                    "Legacy Migration Plan"
                } else {
                    "Recent Chat"
                };
                let ts = 1_700_000_000_000 + i * 1_000;
                conn
                    .execute(
                        "INSERT INTO agent_sessions (id, title, permission_mode, updated_at_ms, created_at_ms)
                         VALUES (?1, ?2, 'ask', ?3, ?3)",
                        (&format!("chat-{i:04}"), title, ts),
                    )
                    .expect("insert chat");
            }
            conn.execute_batch("COMMIT").expect("commit");
        }
        let _ = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Newest Chat".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create chat");

        let mut snap =
            load_spanbay_objects_snapshot(rt.state(), Some("ws-trunc"), "", Language::En);
        assert_eq!(snap.by_group[&SpanBayObjectGroup::History].len(), 100);
        assert!(snap.history_truncated);
        assert_eq!(snap.by_group[&SpanBayObjectGroup::Chats].len(), 200);
        assert!(snap.chats_truncated);
        assert!(
            !snap.by_group[&SpanBayObjectGroup::History]
                .iter()
                .any(|h| h.name.contains("Legacy Billing")),
            "first-screen snapshot should only contain the 100 newest history rows"
        );
        assert!(
            !snap.by_group[&SpanBayObjectGroup::Chats]
                .iter()
                .any(|c| c.name == "Legacy Migration Plan"),
            "first-screen snapshot should only contain the 200 newest chats"
        );

        assert_eq!(snap.needs_server_search(None, ""), (false, false));
        assert_eq!(snap.needs_server_search(None, "legacy"), (true, true));
        assert_eq!(
            snap.needs_server_search(Some(SpanBayObjectGroup::History), "legacy"),
            (true, false)
        );
        assert_eq!(
            snap.needs_server_search(Some(SpanBayObjectGroup::Chats), "legacy"),
            (false, true)
        );
        assert_eq!(
            snap.needs_server_search(Some(SpanBayObjectGroup::Requests), "legacy"),
            (false, false)
        );

        let hits = search_spanbay_objects(
            rt.state(),
            Some("ws-trunc"),
            "",
            "legacy",
            true,
            true,
            Language::En,
        );
        snap.set_search_overlay(hits);

        let global_groups = rank_at_groups(&RankAtInput {
            raw_query: "legacy",
            dir_bound: false,
            root_label: "",
            cat_filter: None,
            file_results: &[],
            file_results_dir_prefix: None,
            search_in_flight: false,
            object_cache: Some(&snap),
        });
        let all_names: Vec<&str> = global_groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.name.as_str()))
            .collect();
        assert!(
            all_names.iter().any(|n| n.contains("Legacy Billing")),
            "global @legacy must find truncated history item: {all_names:?}"
        );
        assert!(
            all_names.contains(&"Legacy Migration Plan"),
            "global @legacy must find truncated chat item: {all_names:?}"
        );

        let hist_groups = rank_at_groups(&RankAtInput {
            raw_query: "legacy",
            dir_bound: true,
            root_label: "ws",
            cat_filter: Some(SpanBayObjectGroup::History),
            file_results: &[],
            file_results_dir_prefix: None,
            search_in_flight: false,
            object_cache: Some(&snap),
        });
        let hist_matches: Vec<&str> = hist_groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.name.as_str()))
            .filter(|n| n.contains("Legacy Billing"))
            .collect();
        assert_eq!(hist_matches.len(), 1);

        snap.clear_search_overlay();
        assert_eq!(
            snap.items_for_group(SpanBayObjectGroup::History, "").len(),
            100
        );
        rt.shutdown_blocking();
    }
}
