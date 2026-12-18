//! Tab editor snapshotting, workspace tab-session persistence, and unresolved-variable scanning.

use std::sync::{Arc, Mutex, PoisonError, atomic::Ordering};

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    EditorTab, SessionTab, TAB_SESSION_VERSION, TabSession, tab_session_save,
};
use spanbay_desktop::core::model::{
    ApiKeyLocation, AuthConfig, KeyValue, NetworkField, OAuth2ClientAuth, OAuth2GrantType,
    RequestBody,
};

use super::RequestsView;
use super::model::{AiEdTab, AuthKind, HttpEdTab, OpenTab, RequestTabState, build_ai_body_json};

impl RequestsView {
    /// Drops an in-flight "open saved request" once the user picked another target. Editing or
    /// sending in the current tab does not cancel it.
    pub(super) fn cancel_pending_open(&mut self) {
        self.open_request_task = None;
        self.open_request_generation = self.open_request_generation.wrapping_add(1);
    }

    /// Snapshots all shared GPUI editor widgets back into the currently active tab.
    pub fn snapshot_active_tab(&mut self, cx: &Context<Self>) {
        let (is_req, is_ai, is_runner, is_container) = match self.active_tab() {
            Some(OpenTab::Request(t)) => (true, t.is_ai(), false, false),
            Some(OpenTab::Runner(_)) => (false, false, true, false),
            Some(OpenTab::Container(_)) => (false, false, false, true),
            None => return,
        };

        if is_runner {
            let r_iter = self.runner_iter_input.read(cx).value().trim().to_owned();
            let r_delay = self.runner_delay_input.read(cx).value().trim().to_owned();
            if let Some(OpenTab::Runner(run)) = self.active_tab_mut() {
                if let Ok(it) = r_iter.parse::<u32>() {
                    run.iterations = it.clamp(1, 500);
                }
                if let Ok(dl) = r_delay.parse::<u64>() {
                    run.delay_ms = dl.min(60_000);
                }
            }
            return;
        }
        if is_container {
            let c_name = self.container_name_input.read(cx).value();
            let c_desc = self.container_desc_input.read(cx).text().clone();
            let c_pre = self.container_pre_editor.read(cx).text().clone();
            let c_post = self.container_post_editor.read(cx).text().clone();
            if let Some(OpenTab::Container(c)) = self.active_tab_mut()
                && (c.name.as_str() != c_name.as_ref()
                    || c_desc != c.description.as_str()
                    || c_pre != c.pre_request_script.as_str()
                    || c_post != c.test_script.as_str())
            {
                c.dirty = true;
                c.name = c_name.to_string();
                c.description = c_desc.to_string();
                c.pre_request_script = c_pre.to_string();
                c.test_script = c_post.to_string();
            }
            return;
        }
        if !is_req {
            return;
        }

        let name = self.name_input.read(cx).value();
        let pre_script = self.pre_script_editor.read(cx).text().clone();
        let post_script = self.post_script_editor.read(cx).text().clone();
        let docs = self.docs_input.read(cx).text().clone();
        let f1 = self.auth_f1.read(cx).value();
        let f2 = self.auth_f2.read(cx).value();
        let f3 = self.auth_f3.read(cx).value();
        let f4 = self.auth_f4.read(cx).value();
        let f5 = self.auth_f5.read(cx).value();
        let f6 = self.auth_f6.read(cx).value();
        let net_to = self.net_timeout_input.read(cx).value();
        let net_tot = self.net_total_timeout_input.read(cx).value();
        let net_ret = self.net_retry_input.read(cx).value();
        let net_red = self.net_max_redir_input.read(cx).value();
        let net_prx = self.net_proxy_input.read(cx).value();
        let (f1, f2, f3, f4, f5, f6) = (
            f1.as_ref(),
            f2.to_string(),
            f3.as_ref(),
            f4.to_string(),
            f5.as_ref(),
            f6.as_ref(),
        );
        let (net_to, net_tot, net_ret, net_red, net_prx) = (
            net_to.trim(),
            net_tot.trim(),
            net_ret.trim(),
            net_red.trim(),
            net_prx.trim().to_owned(),
        );

        let ai_fields = is_ai.then(|| {
            (
                self.ai_custom_url_input.read(cx).value(),
                self.ai_custom_model_input.read(cx).value(),
                self.ai_temp_input.read(cx).value(),
                self.ai_max_tok_input.read(cx).value(),
                self.ai_top_p_input.read(cx).value(),
                self.ai_tools_editor.read(cx).text().clone(),
                self.ai_raw_editor.read(cx).text().clone(),
            )
        });
        let http_fields = (!is_ai).then(|| {
            (
                self.url_input.read(cx).value(),
                self.body_editor.read(cx).text().clone(),
                self.gql_vars_editor.read(cx).value(),
                self.binary_path_input.read(cx).value(),
            )
        });

        let keep_renamed = self.pending_name_hydrate;
        if let Some(OpenTab::Request(tab)) = self.active_tab_mut() {
            if !keep_renamed && tab.draft.name.as_str() != name.as_ref() {
                tab.draft.name = name.to_string();
            }
            if pre_script != tab.draft.pre_request_script.as_str() {
                tab.draft.pre_request_script = pre_script.to_string();
            }
            if post_script != tab.draft.test_script.as_str() {
                tab.draft.test_script = post_script.to_string();
            }
            if docs != tab.draft.description.as_str() {
                tab.draft.description = docs.to_string();
            }

            if let Some((ai_url, ai_model, ai_temp, ai_max_tok, ai_top_p, ai_tools, ai_raw)) =
                ai_fields
            {
                if tab.ai_params.temperature.as_str() != ai_temp.as_ref() {
                    tab.ai_params.temperature = ai_temp.to_string();
                }
                if tab.ai_params.max_tokens.as_str() != ai_max_tok.as_ref() {
                    tab.ai_params.max_tokens = ai_max_tok.to_string();
                }
                if tab.ai_params.top_p.as_str() != ai_top_p.as_ref() {
                    tab.ai_params.top_p = ai_top_p.to_string();
                }
                if ai_tools != tab.ai_tools_json.as_str() {
                    tab.ai_tools_json = ai_tools.to_string();
                }
                if let Some(ai) = &mut tab.draft.ai {
                    if let spanbay_desktop::core::model::ai_request::AiTarget::Custom { model } =
                        &mut ai.target
                    {
                        if model.as_str() != ai_model.as_ref() {
                            *model = ai_model.to_string();
                        }
                        if tab.draft.url.as_str() != ai_url.as_ref() {
                            tab.draft.url = ai_url.to_string();
                        }
                    }
                    if tab.ai_ed_tab == AiEdTab::RawJson {
                        tab.draft.body = RequestBody::Json {
                            content: ai_raw.to_string(),
                        };
                    } else {
                        let content = build_ai_body_json(
                            ai.protocol,
                            ai.target.model(),
                            &tab.ai_messages,
                            &tab.ai_params,
                            &tab.ai_tools_json,
                        );
                        tab.draft.body = RequestBody::Json { content };
                    }
                }
            } else if let Some((url, body_txt, gql_vars, bin_path)) = http_fields {
                if tab.draft.url.as_str() != url.as_ref() {
                    tab.draft.url = url.to_string();
                }
                match &mut tab.draft.body {
                    RequestBody::Json { content } | RequestBody::RawText { content, .. } => {
                        if body_txt != content.as_str() {
                            *content = body_txt.to_string();
                        }
                    }
                    RequestBody::Graphql {
                        query,
                        variables_json,
                        ..
                    } => {
                        if body_txt != query.as_str() {
                            *query = body_txt.to_string();
                        }
                        let trimmed = gql_vars.trim();
                        *variables_json = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                    }
                    RequestBody::Binary { file_path, .. }
                        if file_path.as_str() != bin_path.as_ref() =>
                    {
                        *file_path = bin_path.to_string();
                    }
                    _ => {}
                }
            }
            // Snapshot Auth fields
            match &mut tab.draft.auth {
                AuthConfig::Bearer { token_ref } => *token_ref = f1.trim().to_owned(),
                AuthConfig::Basic {
                    username,
                    password_ref,
                } => {
                    *username = f1.trim().to_owned();
                    *password_ref = f2;
                }
                AuthConfig::ApiKey { key, value_ref, .. } => {
                    *key = f1.trim().to_owned();
                    *value_ref = f2;
                }
                AuthConfig::OAuth2 {
                    access_token_url,
                    client_id,
                    client_secret_ref,
                    username,
                    password_ref,
                    scope,
                    authorization_url,
                    grant_type,
                    ..
                } => {
                    *access_token_url = f2.trim().to_owned();
                    *client_id = f3.trim().to_owned();
                    *client_secret_ref = f4;
                    *scope = f5.trim().to_owned();
                    *authorization_url = f6.trim().to_owned();
                    if *grant_type == OAuth2GrantType::Password {
                        if let Some((u, p)) = f1.split_once(':') {
                            *username = u.trim().to_owned();
                            *password_ref = p.to_owned();
                        } else {
                            *username = f1.trim().to_owned();
                            password_ref.clear();
                        }
                    }
                }
                AuthConfig::Digest {
                    username,
                    password_ref,
                } => {
                    *username = f1.trim().to_owned();
                    *password_ref = (!f2.is_empty()).then_some(f2);
                }
                AuthConfig::AwsSignatureV4 {
                    access_key,
                    secret_key_ref,
                    region,
                    service,
                    session_token_ref,
                } => {
                    *access_key = f1.trim().to_owned();
                    *secret_key_ref = (!f2.is_empty()).then_some(f2);
                    *region = f3.trim().to_owned();
                    *service = f4.trim().to_owned();
                    *session_token_ref = (!f5.trim().is_empty()).then(|| f5.trim().to_owned());
                }
                _ => {}
            }

            // Snapshot Network fields (preserve inherited fields untouched so global values
            // are never copied into per-request overrides on tab switch).
            let net = &mut tab.draft.network_options;
            if !net.inherit.contains(&NetworkField::TimeoutMs)
                && let Ok(ms) = net_to.parse::<u64>()
            {
                net.timeout_ms = ms.clamp(1, 3_600_000);
            }
            net.total_timeout_ms = net_tot.parse::<u64>().ok().filter(|v| *v > 0);
            if !net.inherit.contains(&NetworkField::RetryCount)
                && let Ok(r) = net_ret.parse::<u8>()
            {
                net.retry_count = r.min(10);
            }
            if !net.inherit.contains(&NetworkField::MaxRedirects)
                && let Ok(m) = net_red.parse::<u32>()
            {
                net.max_redirects = m.min(50);
            }
            if !net.inherit.contains(&NetworkField::ProxyUrl) {
                net.proxy_url = (!net_prx.is_empty()).then_some(net_prx);
            }
            tab.recompute_dirty();
        }
    }

    fn build_tab_session(&self) -> TabSession {
        TabSession {
            version: TAB_SESSION_VERSION,
            active_tab_id: self.active_tab_id.clone(),
            tabs: self
                .tabs
                .iter()
                .filter_map(|t| match t {
                    OpenTab::Request(r) => Some(SessionTab {
                        tab_id: r.tab_id.clone(),
                        request_id: r.saved_request_id.clone(),
                        history_entry_id: None,
                        dirty: r.dirty,
                        draft: Some(r.draft.clone()),
                        editor_tab: Some(to_session_editor_tab(r)),
                        preview: false,
                        proxy_password_lost: false,
                    }),
                    _ => None,
                })
                .collect(),
        }
    }

    /// Persists open request tabs per workspace via `tab_session_save`.
    pub fn persist_tab_session(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let session = self.build_tab_session();
        let version = Arc::clone(self.tab_session_versions.entry(ws_id.clone()).or_default());
        let sequence = version.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let lock = Arc::clone(&self.tab_session_write_lock);
        self.run_blocking(
            cx,
            move |state| {
                let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                if version.load(Ordering::SeqCst) != sequence {
                    return Ok(());
                }
                tab_session_save(state, &ws_id, &session)
            },
            |this, res, cx| this.report_tab_session_result(res, cx),
        );
    }

    /// Skips every queued tab-session save of `ws_id` and returns the write lock: a workspace
    /// delete that holds it runs after any save already in progress, never before one.
    pub fn retire_tab_session(&mut self, ws_id: &str) -> Arc<Mutex<()>> {
        if let Some(version) = self.tab_session_versions.get(ws_id) {
            version.fetch_add(1, Ordering::SeqCst);
        }
        Arc::clone(&self.tab_session_write_lock)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn tab_session_write_lock(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.tab_session_write_lock)
    }

    /// Number of outstanding request-view tasks, for headless synchronization.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn pending_task_count(&self) -> usize {
        self.pending_tasks.len()
    }

    /// Raises one error toast per failure streak so unsaved drafts never vanish silently.
    fn report_tab_session_result(
        &mut self,
        res: Result<(), spanbay_desktop::core::error::AppError>,
        cx: &mut Context<Self>,
    ) {
        match res {
            Ok(()) => self.tab_session_failed = false,
            Err(err) if !self.tab_session_failed => {
                self.tab_session_failed = true;
                let msg = crate::ui::tr(cx)
                    .requests()
                    .act_tab_session_save_failed(err.message());
                crate::ui::push_toast(spanbay_desktop::state::ToastKind::Error, msg, cx);
            }
            Err(_) => {}
        }
    }

    /// Snapshots active editor widgets and flushes the workspace tab session synchronously before exit.
    pub fn flush_tab_session_sync(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), spanbay_desktop::core::error::AppError> {
        self.snapshot_active_tab(cx);
        let Some(ws_id) = self.workspace_id.clone() else {
            return Ok(());
        };
        let session = self.build_tab_session();
        self.tab_session_versions
            .entry(ws_id.clone())
            .or_default()
            .fetch_add(1, Ordering::SeqCst);
        let _guard = self
            .tab_session_write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        tab_session_save(crate::bridge::runtime(cx).state(), &ws_id, &session)
    }

    pub(super) fn rebuild_tree_index(&mut self) {
        self.tree_index = super::model::SidebarTreeIndex::rebuild(&self.folders, &self.requests);
        self.sidebar_cache.borrow_mut().invalidate();
    }

    pub(super) fn upsert_sidebar_request(
        &mut self,
        request: &spanbay_desktop::core::model::Request,
    ) {
        if self.workspace_id.as_deref() != Some(request.workspace_id.as_str()) {
            return;
        }
        let row = spanbay_desktop::core::model::SidebarRequest::from(request);
        if let Some(existing) = self
            .requests
            .iter_mut()
            .find(|existing| existing.id == row.id)
        {
            if *existing == row {
                return;
            }
            *existing = row;
        } else {
            self.requests.push(row);
        }
        self.rebuild_tree_index();
    }

    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }

    pub(super) fn run_async<F, T, Build, Done>(
        &mut self,
        cx: &mut Context<Self>,
        build: Build,
        done: Done,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
        Build: FnOnce(spanbay_desktop::core::app::AppState) -> F,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_async(cx, build, done);
    }
    #[must_use]
    pub fn active_tab(&self) -> Option<&OpenTab> {
        let id = self.active_tab_id.as_deref()?;
        self.tabs.iter().find(|t| t.tab_id() == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut OpenTab> {
        let id = self.active_tab_id.as_deref()?;
        let tab = self.tabs.iter_mut().find(|t| t.tab_id() == id)?;
        if let OpenTab::Request(request) = &mut *tab {
            request.touch_draft();
        }
        Some(tab)
    }

    #[must_use]
    pub fn active_req(&self) -> Option<&RequestTabState> {
        match self.active_tab()? {
            OpenTab::Request(t) => Some(t),
            _ => None,
        }
    }

    pub fn active_req_mut(&mut self) -> Option<&mut RequestTabState> {
        match self.active_tab_mut()? {
            OpenTab::Request(t) => Some(t),
            _ => None,
        }
    }

    pub fn tab_req_mut(&mut self, tab_id: &str) -> Option<&mut RequestTabState> {
        self.tabs.iter_mut().find_map(|t| match t {
            OpenTab::Request(r) if r.tab_id == tab_id => {
                r.touch_draft();
                Some(r.as_mut())
            }
            _ => None,
        })
    }

    /// Mutable access to a tab's response/execution fields without bumping `draft_version`.
    pub fn tab_req_response_mut(&mut self, tab_id: &str) -> Option<&mut RequestTabState> {
        self.tabs.iter_mut().find_map(|t| match t {
            OpenTab::Request(r) if r.tab_id == tab_id => Some(r.as_mut()),
            _ => None,
        })
    }

    pub fn mark_active_dirty(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_tab_id.as_deref() else {
            return;
        };
        if let Some(OpenTab::Request(tab)) = self.tabs.iter_mut().find(|t| t.tab_id() == id) {
            tab.dirty = true;
            cx.notify();
        }
    }
    // ── Keyboard shortcut handlers (called from AppShell when Requests is active) ──
}

fn to_session_editor_tab(r: &RequestTabState) -> EditorTab {
    if r.is_ai() {
        match r.ai_ed_tab {
            AiEdTab::Messages => EditorTab::Messages,
            AiEdTab::Params => EditorTab::Parameters,
            AiEdTab::Tools => EditorTab::Tools,
            AiEdTab::RawJson => EditorTab::RawJson,
            AiEdTab::Assertions => EditorTab::Assertions,
            AiEdTab::Scripts => EditorTab::Scripts,
        }
    } else {
        match r.http_ed_tab {
            HttpEdTab::Params => EditorTab::Params,
            HttpEdTab::Headers => EditorTab::Headers,
            HttpEdTab::Auth => EditorTab::Auth,
            HttpEdTab::Body => EditorTab::Body,
            HttpEdTab::Assertions => EditorTab::Assertions,
            HttpEdTab::Scripts => EditorTab::Scripts,
            HttpEdTab::Network => EditorTab::Network,
            HttpEdTab::Docs => EditorTab::Docs,
        }
    }
}

/// Ensures default AuthConfig struct for switching between the 8 auth schemes.
pub(super) fn default_auth_for_kind(kind: AuthKind) -> AuthConfig {
    match kind {
        AuthKind::Inherit => AuthConfig::Inherit,
        AuthKind::None => AuthConfig::None,
        AuthKind::Bearer => AuthConfig::Bearer {
            token_ref: "{{token}}".into(),
        },
        AuthKind::Basic => AuthConfig::Basic {
            username: String::new(),
            password_ref: String::new(),
        },
        AuthKind::ApiKey => AuthConfig::ApiKey {
            key: "X-API-Key".into(),
            value_ref: "{{api_key}}".into(),
            location: ApiKeyLocation::Header,
        },
        AuthKind::OAuth2 => AuthConfig::OAuth2 {
            grant_type: OAuth2GrantType::ClientCredentials,
            access_token_url: String::new(),
            client_id: String::new(),
            client_secret_ref: String::new(),
            username: String::new(),
            password_ref: String::new(),
            scope: String::new(),
            authorization_url: String::new(),
            redirect_port: None,
            client_auth: OAuth2ClientAuth::Body,
            extra_params: Vec::<KeyValue>::new(),
        },
        AuthKind::Digest => AuthConfig::Digest {
            username: String::new(),
            password_ref: None,
        },
        AuthKind::AwsSigV4 => AuthConfig::AwsSignatureV4 {
            access_key: String::new(),
            secret_key_ref: None,
            region: "us-east-1".into(),
            service: "execute-api".into(),
            session_token_ref: None,
        },
    }
}
