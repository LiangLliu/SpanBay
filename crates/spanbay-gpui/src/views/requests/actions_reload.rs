//! Workspace and active request context refreshes.

use gpui_kit::Context;
use spanbay_desktop::core::app::factory_service::new_entity_id;
use spanbay_desktop::core::app::request_model_service::{
    EffectiveAuthInput, request_effective_auth,
};
use spanbay_desktop::core::app::tab_session_service::tab_session_load;
use spanbay_desktop::core::app::workspace_service::with_folder_revision;
use spanbay_desktop::core::app::{
    ai_config_get_impl, collection_list_impl, environment_list_impl,
    environment_resolved_list_impl, settings_get_impl,
};
use spanbay_desktop::core::model::{NetworkOptions, Request};

use super::RequestsView;
use super::model::{OpenTab, RequestTabState};
use crate::bridge::{spawn_async_into, spawn_blocking_into};

impl RequestsView {
    /// Reloads collections, nested folders, requests, environments, and optionally restores saved tabs.
    pub fn reload_workspace(
        &mut self,
        workspace_id: String,
        restore_tabs: bool,
        cx: &mut Context<Self>,
    ) {
        if self.workspace_id.as_deref() != Some(workspace_id.as_str()) {
            return;
        }
        if restore_tabs {
            self.pending_restore_tabs = true;
        }
        let expected_workspace = workspace_id.clone();
        let active_env = self.active_env_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let settings = settings_get_impl(state);
                let cols = collection_list_impl(state, workspace_id.clone()).unwrap_or_default();
                let folders = spanbay_desktop::core::model::WorkspaceId::new(&workspace_id)
                    .ok()
                    .and_then(|ws| state.store().list_workspace_folders(&ws).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(with_folder_revision)
                    .collect::<Vec<_>>();
                let reqs = spanbay_desktop::core::model::WorkspaceId::new(&workspace_id)
                    .ok()
                    .and_then(|ws| state.store().list_request_sidebar_rows(&ws).ok())
                    .unwrap_or_default();
                let envs = environment_list_impl(state, workspace_id.clone()).unwrap_or_default();
                let restored = if restore_tabs {
                    tab_session_load(state, &workspace_id).ok().flatten()
                } else {
                    None
                };
                let first = if restore_tabs && restored.as_ref().is_none_or(|s| s.tabs.is_empty()) {
                    let ws = spanbay_desktop::core::model::WorkspaceId::new(&workspace_id).ok();
                    let id = reqs
                        .first()
                        .and_then(|r| spanbay_desktop::core::model::RequestId::new(&r.id).ok());
                    ws.zip(id)
                        .and_then(|(ws, id)| state.store().get_request(&ws, &id).ok().flatten())
                        .map(spanbay_desktop::core::app::workspace_service::with_request_revision)
                } else {
                    None
                };
                let eff_env = active_env
                    .filter(|id| envs.iter().any(|e| &e.id == id))
                    .or_else(|| envs.first().map(|e| e.id.clone()));
                let resolved =
                    environment_resolved_list_impl(state, workspace_id, eff_env.clone(), None)
                        .unwrap_or_default();
                (
                    settings, cols, folders, reqs, envs, eff_env, resolved, restored, first,
                )
            },
            move |this,
                  (settings, cols, folders, reqs, envs, eff_env, resolved, restored, first),
                  cx| {
                this.reload_task = None;
                if this.workspace_id.as_deref() != Some(expected_workspace.as_str()) {
                    return;
                }
                this.settings = settings;
                this.collections = cols;
                this.folders = folders;
                this.requests = reqs;
                this.rebuild_tree_index();
                this.environments = envs;
                this.active_env_id = eff_env;
                this.resolved_vars = resolved;
                this.unresolved_cache.borrow_mut().take();

                if restore_tabs && this.tabs.is_empty() {
                    if let Some(session) = restored
                        && !session.tabs.is_empty()
                    {
                        for rt in session.tabs {
                            let saved = rt.request_id.is_some();
                            let mut st =
                                RequestTabState::from_request(rt.tab_id.clone(), rt.draft, saved);
                            st.dirty = rt.dirty;
                            this.tabs.push(OpenTab::Request(Box::new(st)));
                        }
                        this.active_tab_id = session
                            .active_tab_id
                            .or_else(|| this.tabs.first().map(|t| t.tab_id().to_owned()));
                    } else if let Some(first) = first {
                        let tid = format!("tab-{}", first.id.as_str());
                        this.tabs
                            .push(OpenTab::Request(Box::new(RequestTabState::from_request(
                                tid.clone(),
                                first,
                                true,
                            ))));
                        this.active_tab_id = Some(tid);
                    } else if let Some(ws) = this.workspace_id.clone()
                        && let Ok(mut blank) = Request::new(
                            new_entity_id("req"),
                            &ws,
                            "Untitled Request",
                            "https://httpbin.org/get",
                        )
                    {
                        blank.network_options = NetworkOptions::from(&this.settings.network);
                        let tid = new_entity_id("tab-draft");
                        this.tabs
                            .push(OpenTab::Request(Box::new(RequestTabState::from_request(
                                tid.clone(),
                                blank,
                                false,
                            ))));
                        this.active_tab_id = Some(tid);
                    }
                    this.pending_hydrate = true;
                    this.refresh_effective_auth(cx);
                }
                if restore_tabs || !this.tabs.is_empty() {
                    this.pending_restore_tabs = false;
                }
                cx.notify();
            },
        );
        self.reload_task = Some(task);
    }

    pub fn reload_workspace_no_window(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        if self.workspace_id.as_deref() != Some(workspace_id.as_str()) {
            return;
        }
        if self.pending_restore_tabs && self.tabs.is_empty() {
            self.reload_workspace(workspace_id, true, cx);
            return;
        }
        let expected_workspace = workspace_id.clone();
        let active_env = self.active_env_id.clone();
        let active_col = self.active_req().and_then(|t| {
            t.draft
                .collection_id
                .as_ref()
                .map(|c| c.as_str().to_owned())
        });
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let settings = settings_get_impl(state);
                let cols = collection_list_impl(state, workspace_id.clone()).unwrap_or_default();
                let folders = spanbay_desktop::core::model::WorkspaceId::new(&workspace_id)
                    .ok()
                    .and_then(|ws| state.store().list_workspace_folders(&ws).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(with_folder_revision)
                    .collect::<Vec<_>>();
                let reqs = spanbay_desktop::core::model::WorkspaceId::new(&workspace_id)
                    .ok()
                    .and_then(|ws| state.store().list_request_sidebar_rows(&ws).ok())
                    .unwrap_or_default();
                let envs = environment_list_impl(state, workspace_id.clone()).unwrap_or_default();
                let eff_env = active_env.filter(|id| envs.iter().any(|e| &e.id == id));
                let resolved = environment_resolved_list_impl(
                    state,
                    workspace_id,
                    eff_env.clone(),
                    active_col,
                )
                .unwrap_or_default();
                (settings, cols, folders, reqs, envs, eff_env, resolved)
            },
            move |this, (settings, cols, folders, reqs, envs, eff_env, resolved), cx| {
                this.reload_task = None;
                if this.workspace_id.as_deref() != Some(expected_workspace.as_str()) {
                    return;
                }
                this.settings = settings;
                this.collections = cols;
                this.folders = folders;
                this.requests = reqs;
                this.rebuild_tree_index();
                this.environments = envs;
                if this.active_env_id.is_some() {
                    this.active_env_id = eff_env;
                }
                this.resolved_vars = resolved;
                this.unresolved_cache.borrow_mut().take();
                cx.notify();
            },
        );
        self.reload_task = Some(task);
    }

    pub fn reload_ai_catalog(&mut self, cx: &mut Context<Self>) {
        let task = spawn_async_into(
            cx,
            |state| async move { ai_config_get_impl(&state).await.ok() },
            |this, cfg, cx| {
                if let Some(c) = cfg {
                    this.providers = c.providers;
                    this.models = c.models;
                    cx.notify();
                }
            },
        );
        self.ai_catalog_task = Some(task);
    }

    pub fn reload_resolved_vars(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace_id.clone() else {
            return;
        };
        let expected_ws = ws.clone();
        let env_id = self.active_env_id.clone();
        let col_id = self.active_req().and_then(|t| {
            t.draft
                .collection_id
                .as_ref()
                .map(|c| c.as_str().to_owned())
        });
        let task = spawn_blocking_into(
            cx,
            move |state| {
                environment_resolved_list_impl(state, ws, env_id, col_id).unwrap_or_default()
            },
            move |this, vars, cx| {
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                this.resolved_vars = vars;
                this.unresolved_cache.borrow_mut().take();
                cx.notify();
            },
        );
        self.resolved_vars_task = Some(task);
    }

    pub fn refresh_effective_auth(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace_id.clone() else {
            return;
        };
        let Some(tab) = self.active_req() else {
            return;
        };
        let tid = tab.tab_id.clone();
        let input = EffectiveAuthInput {
            workspace_id: ws,
            request_id: None,
            collection_id: tab
                .draft
                .collection_id
                .as_ref()
                .map(|c| c.as_str().to_owned()),
            folder_id: tab.draft.folder_id.as_ref().map(|f| f.as_str().to_owned()),
            auth: Some(tab.draft.auth.clone()),
        };
        let task = spawn_blocking_into(
            cx,
            move |state| request_effective_auth(state, input).ok(),
            move |this, eff, cx| {
                if let Some(t) = this.tab_req_mut(&tid) {
                    t.effective_auth = eff;
                    cx.notify();
                }
            },
        );
        self.effective_auth_task = Some(task);
    }
}
