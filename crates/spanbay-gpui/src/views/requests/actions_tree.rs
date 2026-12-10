//! Request tab open/switch/close, dirty checks, and save/save-as.

use gpui_kit::{Context, Focusable as _, Window};

use spanbay_desktop::core::app::factory_service::prefixed_uuid_id;
use spanbay_desktop::core::app::{request_save_checked_impl, request_save_impl};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::{
    HttpMethod, NetworkOptions, ProtocolKind, Request, RequestBody,
};

use super::RequestsView;
use super::model::{
    ActiveModal, HttpEdTab, NewRequestKind, OpenTab, RequestTabState, default_ai_request,
};
use crate::ui::Tone;

impl RequestsView {
    // ── Multi-tab lifecycle ──────────────────────────────────────────────────

    pub fn open_request_tab(&mut self, req: &Request, window: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let req_id = req.id.as_str();
        if let Some(existing_id) = self.tabs.iter().find_map(|t| match t {
            OpenTab::Request(r) if r.saved_request_id.as_deref() == Some(req_id) => {
                Some(r.tab_id.clone())
            }
            _ => None,
        }) {
            self.active_tab_id = Some(existing_id);
        } else {
            let tid = prefixed_uuid_id(&format!("tab-{req_id}"));
            self.tabs
                .push(OpenTab::Request(Box::new(RequestTabState::from_request(
                    tid.clone(),
                    req.clone(),
                    true,
                ))));
            self.active_tab_id = Some(tid);
        }
        self.hydrate_active_tab(window, cx);
        self.refresh_effective_auth(cx);
        self.reload_resolved_vars(cx);
        self.persist_tab_session(cx);
        cx.notify();
    }

    pub fn open_new_request_tab(
        &mut self,
        kind: NewRequestKind,
        collection_id: Option<String>,
        folder_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspace_id.clone() else {
            return;
        };
        self.snapshot_active_tab(cx);
        let first_model = self.first_enabled_model_tuple();
        let id = prefixed_uuid_id("req");
        let Some(mut req) = (match kind {
            NewRequestKind::AiApi => default_ai_request(
                &ws,
                "New AI Request",
                first_model
                    .as_ref()
                    .map(|(a, b, c, d)| (a.as_str(), b.as_str(), c.as_str(), d.as_str())),
            ),
            NewRequestKind::Graphql => Request::new(
                &id,
                &ws,
                "New GraphQL Query",
                "https://api.example.com/graphql",
            )
            .ok()
            .map(|mut r| {
                r.method = HttpMethod::Post;
                r.protocol = ProtocolKind::Graphql;
                r.body = RequestBody::Graphql {
                    query: "query {\n  viewer {\n    id\n  }\n}".into(),
                    variables_json: Some("{}".into()),
                    operation_name: None,
                };
                r
            }),
            NewRequestKind::Http => {
                Request::new(&id, &ws, "New Request", "https://httpbin.org/get").ok()
            }
        }) else {
            return;
        };
        req.network_options = NetworkOptions::from(&self.settings.network);
        if let Some(cid) = collection_id {
            req.collection_id = spanbay_desktop::core::model::CollectionId::new(cid).ok();
        }
        if let Some(fid) = folder_id {
            req.folder_id = spanbay_desktop::core::model::FolderId::new(fid).ok();
        }
        let tid = prefixed_uuid_id("tab-new");
        let mut tab_state = RequestTabState::from_request(tid.clone(), req, false);
        if kind == NewRequestKind::Graphql {
            tab_state.http_ed_tab = HttpEdTab::Body;
        }
        self.tabs.push(OpenTab::Request(Box::new(tab_state)));
        self.active_tab_id = Some(tid);
        self.hydrate_active_tab(window, cx);
        match kind {
            NewRequestKind::Http => {
                self.url_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
            }
            NewRequestKind::Graphql => {
                self.body_editor.read(cx).focus_handle(cx).focus(window, cx);
            }
            NewRequestKind::AiApi => {
                self.name_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
            }
        }
        self.refresh_effective_auth(cx);
        self.persist_tab_session(cx);
        cx.notify();
    }

    #[must_use]
    pub fn first_enabled_model_tuple(&self) -> Option<(String, String, String, String)> {
        for pv in &self.providers {
            if !pv.provider.enabled {
                continue;
            }
            if let Some(m) = self
                .models
                .iter()
                .find(|m| m.provider_id == pv.provider.id && m.enabled)
            {
                return Some((
                    pv.provider.id.clone(),
                    pv.provider.name.clone(),
                    pv.provider.base_url.clone(),
                    m.model_id.clone(),
                ));
            }
        }
        None
    }

    pub fn switch_to_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request_task = None;
        self.open_request_generation = self.open_request_generation.wrapping_add(1);
        if self.active_tab_id.as_deref() == Some(tab_id) {
            return;
        }
        self.snapshot_active_tab(cx);
        self.active_tab_id = Some(tab_id.to_owned());
        self.hydrate_active_tab(window, cx);
        self.refresh_effective_auth(cx);
        self.reload_resolved_vars(cx);
        self.persist_tab_session(cx);
        cx.notify();
    }

    pub fn request_close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let lang = crate::ui::active_language(cx);
        let dirty_name = self
            .tabs
            .iter()
            .find(|t| t.tab_id() == tab_id)
            .and_then(|t| t.is_dirty().then(|| t.title(lang)));
        if let Some(name) = dirty_name {
            self.active_modal = Some(ActiveModal::ConfirmCloseDirty {
                tab_id: tab_id.to_owned(),
                name,
            });
            cx.notify();
            return;
        }
        self.force_close_tab(tab_id, window, cx);
    }

    pub fn force_close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let was_active = self.active_tab_id.as_deref() == Some(tab_id);
        if let Some(tab) = self.tabs.iter().find(|t| t.tab_id() == tab_id) {
            self.cancel_tab_execution(tab, cx);
        }
        self.tabs.retain(|t| t.tab_id() != tab_id);
        self.tab_stream_tasks.remove(tab_id);
        self.compare_stream_tasks.remove(tab_id);
        self.response_tasks.remove(tab_id);
        if was_active {
            self.active_tab_id = self.tabs.last().map(|t| t.tab_id().to_owned());
            self.hydrate_active_tab(window, cx);
            self.refresh_effective_auth(cx);
            self.reload_resolved_vars(cx);
        }
        self.persist_tab_session(cx);
        cx.notify();
    }

    pub fn save_active_tab(
        &mut self,
        force_overwrite: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot_active_tab(cx);
        let Some(tab) = self.active_req() else {
            return;
        };
        let tid = tab.tab_id.clone();
        let ws_id = tab.draft.workspace_id.as_str().to_owned();
        let input = tab.to_save_input();
        let base_rev = if force_overwrite {
            None
        } else {
            tab.revision.clone()
        };
        let req_name = input.name.clone();
        self.run_blocking(
            cx,
            move |state| request_save_checked_impl(state, input, base_rev.as_deref()),
            move |this, res, cx| {
                match res {
                    Ok(saved) => {
                        if let Some(t) = this.tab_req_mut(&tid) {
                            t.saved_request_id = Some(saved.id.as_str().to_owned());
                            t.revision = saved.revision.clone();
                            t.draft = saved.clone();
                            t.saved_snapshot = Some(saved.clone());
                            t.dirty = false;
                        }
                        this.upsert_sidebar_request(&saved);
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).requests().act_saved_item(&saved.name),
                        ));
                        this.reload_workspace_no_window(ws_id, cx);
                        this.persist_tab_session(cx);
                    }
                    Err(AppError::Conflict { .. }) => {
                        this.active_modal = Some(ActiveModal::StaleWriteConfirm {
                            tab_id: tid,
                            name: req_name,
                        });
                    }
                    Err(err) => {
                        this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn save_active_as(
        &mut self,
        name: String,
        collection_id: Option<String>,
        folder_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot_active_tab(cx);
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        if !name.trim().is_empty() {
            tab.draft.name = name.trim().to_owned();
        }
        tab.draft.collection_id = collection_id
            .as_deref()
            .and_then(|s| spanbay_desktop::core::model::CollectionId::new(s).ok());
        tab.draft.folder_id = folder_id
            .as_deref()
            .and_then(|s| spanbay_desktop::core::model::FolderId::new(s).ok());
        let tid = tab.tab_id.clone();
        let ws_id = tab.draft.workspace_id.as_str().to_owned();
        let input = tab.to_save_input();
        self.name_input
            .update(cx, |i, cx| i.set_value(input.name.clone(), window, cx));
        self.run_blocking(
            cx,
            move |state| request_save_impl(state, input),
            move |this, res, cx| {
                match res {
                    Ok(saved) => {
                        if let Some(t) = this.tab_req_mut(&tid) {
                            t.saved_request_id = Some(saved.id.as_str().to_owned());
                            t.revision = saved.revision.clone();
                            t.draft = saved.clone();
                            t.saved_snapshot = Some(saved.clone());
                            t.dirty = false;
                        }
                        this.upsert_sidebar_request(&saved);
                        this.active_modal = None;
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).requests().act_saved_item(&saved.name),
                        ));
                        this.reload_workspace_no_window(ws_id, cx);
                        this.refresh_effective_auth(cx);
                        this.persist_tab_session(cx);
                    }
                    Err(err) => {
                        this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    // ── Tree CRUD + Undo ─────────────────────────────────────────────────────
}
