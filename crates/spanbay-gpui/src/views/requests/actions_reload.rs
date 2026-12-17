//! Workspace and active request context refreshes.

use gpui_kit::Context;

use spanbay_desktop::core::app::{EffectiveAuthInput, request_effective_auth};
use spanbay_desktop::core::app::{RestoredSession, tab_session_load};
use spanbay_desktop::core::app::{
    ai_config_get, collection_list, environment_list, environment_resolved_list,
    request_get_with_revision, request_sidebar_rows, settings_get, workspace_folder_list,
};
use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::logging::{LogLevel, log_line};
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
        self.reload_workspace_inner(workspace_id, restore_tabs, cx);
    }

    pub fn reload_workspace_no_window(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let restore = self.pending_restore_tabs && self.tabs.is_empty();
        self.reload_workspace_inner(workspace_id, restore, cx);
    }

    fn reload_workspace_inner(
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
        let first_restore = restore_tabs && !self.session_restored;
        let active_env = self.active_env_id.clone();
        let active_col = (!restore_tabs)
            .then(|| {
                self.active_req().and_then(|t| {
                    t.draft
                        .collection_id
                        .as_ref()
                        .map(|c| c.as_str().to_owned())
                })
            })
            .flatten();
        let expected_col = active_col.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let settings = settings_get(state);
                let cols = collection_list(state, workspace_id.clone()).unwrap_or_else(|e| {
                    log_line(
                        LogLevel::Warn,
                        "requests",
                        &format!("collection list failed: {e}"),
                    );
                    Vec::new()
                });
                let folders = workspace_folder_list(state, &workspace_id).unwrap_or_else(|e| {
                    log_line(
                        LogLevel::Warn,
                        "requests",
                        &format!("folder list failed: {e}"),
                    );
                    Vec::new()
                });
                let reqs = request_sidebar_rows(state, &workspace_id).unwrap_or_else(|e| {
                    log_line(
                        LogLevel::Warn,
                        "requests",
                        &format!("sidebar rows failed: {e}"),
                    );
                    Vec::new()
                });
                let envs = environment_list(state, workspace_id.clone()).unwrap_or_else(|e| {
                    log_line(
                        LogLevel::Warn,
                        "requests",
                        &format!("environment list failed: {e}"),
                    );
                    Vec::new()
                });
                let skip_session = first_restore && !settings.general.restore_session;
                let restored = if restore_tabs {
                    tab_session_load(state, &workspace_id)
                        .ok()
                        .flatten()
                        .map(|session| unsaved_only_if(skip_session, session))
                } else {
                    None
                };
                let first = if restore_tabs && restored.as_ref().is_none_or(|s| s.tabs.is_empty()) {
                    reqs.first().and_then(|r| {
                        request_get_with_revision(state, &workspace_id, &r.id).unwrap_or_else(|e| {
                            log_line(
                                LogLevel::Warn,
                                "requests",
                                &format!("first request load failed: {e}"),
                            );
                            None
                        })
                    })
                } else {
                    None
                };
                let eff_env = active_env
                    .filter(|id| envs.iter().any(|e| &e.id == id))
                    .or_else(|| {
                        restore_tabs
                            .then(|| envs.first().map(|e| e.id.clone()))
                            .flatten()
                    });
                let resolved =
                    environment_resolved_list(state, workspace_id, eff_env.clone(), active_col)
                        .unwrap_or_else(|e| {
                            log_line(
                                LogLevel::Warn,
                                "requests",
                                &format!("resolved environment list failed: {e}"),
                            );
                            Vec::new()
                        });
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
                if restore_tabs || this.active_env_id.is_some() {
                    this.active_env_id = eff_env;
                }
                let current_col = this.active_req().and_then(|t| {
                    t.draft
                        .collection_id
                        .as_ref()
                        .map(|c| c.as_str().to_owned())
                });
                if current_col == expected_col {
                    this.resolved_vars = resolved;
                    this.unresolved_cache.borrow_mut().take();
                }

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
                            prefixed_uuid("req"),
                            &ws,
                            "Untitled Request",
                            "https://httpbin.org/get",
                        )
                    {
                        blank.network_options = NetworkOptions::from(&this.settings.network);
                        let tid = prefixed_uuid("tab-draft");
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
                    if this
                        .active_req()
                        .is_some_and(|t| t.draft.collection_id.is_some())
                    {
                        this.reload_resolved_vars(cx);
                    }
                }
                if restore_tabs || !this.tabs.is_empty() {
                    this.pending_restore_tabs = false;
                    this.session_restored = true;
                }
                cx.notify();
            },
        );
        self.reload_task = Some(task);
    }

    pub fn reload_ai_catalog(&mut self, cx: &mut Context<Self>) {
        let task = spawn_async_into(
            cx,
            |state| async move { ai_config_get(&state).await.ok() },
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
            move |state| environment_resolved_list(state, ws, env_id, col_id).unwrap_or_default(),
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

/// With `skip` (`general.restore_session` off at launch) keeps only the tabs the sidebar cannot
/// reopen: unsaved edits and never-saved drafts. The focus falls back to the first kept tab.
fn unsaved_only_if(skip: bool, mut session: RestoredSession) -> RestoredSession {
    if skip {
        session.tabs.retain(|t| t.dirty || t.request_id.is_none());
        let active = session.active_tab_id.as_deref();
        if !session
            .tabs
            .iter()
            .any(|t| Some(t.tab_id.as_str()) == active)
        {
            session.active_tab_id = None;
        }
    }
    session
}
