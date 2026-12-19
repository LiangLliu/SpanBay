//! Request tab open/switch/close, dirty checks, and save/save-as.

use gpui_kit::{Context, Focusable as _, Window};

use spanbay_desktop::core::app::{request_save, request_save_checked};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::model::{
    HttpMethod, NetworkOptions, ProtocolKind, Request, RequestBody,
};

use super::RequestsView;
use super::model::{
    ActiveModal, HttpEdTab, NewRequestKind, OpenTab, RequestTabState, default_ai_request,
};
use spanbay_desktop::state::ToastKind;

use crate::ui::Tone;

impl RequestsView {
    // Multi-tab lifecycle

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
            let tid = prefixed_uuid(&format!("tab-{req_id}"));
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
        self.cancel_pending_open();
        self.snapshot_active_tab(cx);
        let first_model = self.first_enabled_model_tuple();
        let id = prefixed_uuid("req");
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
        let tid = prefixed_uuid("tab-new");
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
        self.cancel_pending_open();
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
        self.close_tab_inner(tab_id, Some(window), cx);
    }

    /// Closes `tab_id`; without a window the next render hydrates the newly active tab.
    pub(super) fn close_tab_inner(
        &mut self,
        tab_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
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
            match window {
                Some(window) => self.hydrate_active_tab(window, cx),
                None => self.pending_hydrate = true,
            }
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
        if let Some(tid) = self.active_req().map(|t| t.tab_id.clone()) {
            self.save_tab(&tid, force_overwrite, false, cx);
        }
    }

    /// Saves request tab `tid`. With `close_after`, the tab closes once that save (or the one
    /// already in flight) succeeds and leaves nothing unsaved; a conflict or error keeps it open.
    pub(super) fn save_tab(
        &mut self,
        tid: &str,
        force_overwrite: bool,
        close_after: bool,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab_id.as_deref() == Some(tid) {
            self.snapshot_active_tab(cx);
        }
        let Some(tab) = self.tab_req_response_mut(tid) else {
            return;
        };
        tab.close_after_save |= close_after;
        // One save at a time per tab: a second ⌘S would reuse the same revision and hit a
        // false `Conflict`.
        if tab.saving {
            return;
        }
        tab.saving = true;
        let tid = tab.tab_id.clone();
        let ws_id = tab.draft.workspace_id.as_str().to_owned();
        let sent = tab.draft.clone();
        let input = tab.to_save_input();
        let base_rev = if force_overwrite {
            None
        } else {
            tab.revision.clone()
        };
        let req_name = input.name.clone();
        self.run_blocking(
            cx,
            move |state| request_save_checked(state, input, base_rev.as_deref()),
            move |this, res, cx| {
                let close_after = this.tab_req_response_mut(&tid).is_some_and(|t| {
                    t.saving = false;
                    std::mem::take(&mut t.close_after_save)
                });
                match res {
                    Ok(saved) => {
                        if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                            this.snapshot_active_tab(cx);
                        }
                        let (mut close, mut save_again) = (false, false);
                        if let Some(t) = this.tab_req_mut(&tid) {
                            t.apply_saved(&sent, &saved);
                            // Edits typed while the save was in flight are saved too, then the
                            // tab closes.
                            close = close_after && !t.dirty;
                            save_again = close_after && t.dirty;
                        }
                        this.upsert_sidebar_request(&saved);
                        crate::ui::push_toast(
                            ToastKind::Success,
                            crate::ui::tr(cx).requests().act_saved_item(&saved.name),
                            cx,
                        );
                        this.reload_workspace_no_window(ws_id, cx);
                        if close {
                            this.close_tab_inner(&tid, None, cx);
                        } else {
                            this.persist_tab_session(cx);
                        }
                        if save_again {
                            this.save_tab(&tid, false, true, cx);
                        }
                    }
                    // A late conflict for a tab closed meanwhile has nothing left to overwrite.
                    Err(AppError::Conflict { .. })
                        if this.tabs.iter().any(|t| t.tab_id() == tid) =>
                    {
                        this.active_modal = Some(ActiveModal::StaleWriteConfirm {
                            tab_id: tid,
                            name: req_name,
                            close_after,
                        });
                    }
                    Err(AppError::Conflict { .. }) => {}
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
        if tab.saving {
            return;
        }
        if !name.trim().is_empty() {
            tab.draft.name = name.trim().to_owned();
        }
        tab.draft.collection_id = collection_id
            .as_deref()
            .and_then(|s| spanbay_desktop::core::model::CollectionId::new(s).ok());
        tab.draft.folder_id = folder_id
            .as_deref()
            .and_then(|s| spanbay_desktop::core::model::FolderId::new(s).ok());
        tab.saving = true;
        let tid = tab.tab_id.clone();
        let ws_id = tab.draft.workspace_id.as_str().to_owned();
        let sent = tab.draft.clone();
        let input = tab.to_save_input();
        self.name_input
            .update(cx, |i, cx| i.set_value(input.name.clone(), window, cx));
        self.run_blocking(
            cx,
            move |state| request_save(state, input),
            move |this, res, cx| {
                if let Some(t) = this.tab_req_response_mut(&tid) {
                    t.saving = false;
                }
                match res {
                    Ok(saved) => {
                        if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                            this.snapshot_active_tab(cx);
                        }
                        if let Some(t) = this.tab_req_mut(&tid) {
                            t.apply_saved(&sent, &saved);
                        }
                        this.upsert_sidebar_request(&saved);
                        this.active_modal = None;
                        crate::ui::push_toast(
                            ToastKind::Success,
                            crate::ui::tr(cx).requests().act_saved_item(&saved.name),
                            cx,
                        );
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

    // Tree CRUD + Undo
}
