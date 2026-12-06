//! Collection/Folder/Request CRUD, duplicate, delete + undo, rename, move,
//! and URL <-> Query/Path sync.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::factory_service::new_entity_id;
use spanbay_desktop::core::app::request_model_service::{
    UrlSyncEdit, UrlSyncInput, sync_request_url, url_with_query_params,
};
use spanbay_desktop::core::app::{
    CopyItemInput, CopyItemKind, MoveRequestInput, SaveCollectionInput, SaveFolderInput,
    collection_delete_impl, collection_save_impl, folder_delete_impl, folder_save_impl,
    request_delete_impl, request_move_impl, request_save_impl, restore_deleted_impl,
    tree_copy_impl,
};
use spanbay_desktop::core::model::{AuthConfig, NetworkOptions, Request};

use crate::bridge::{runtime, spawn_blocking_into};
use crate::ui::{Tone, tr};

use super::RequestsView;
use super::model::{OpenTab, RequestTabState, TreeItemKind};

impl RequestsView {
    pub fn set_active_environment(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        if self.active_env_id != env_id {
            self.active_env_id = env_id;
            self.reload_resolved_vars(cx);
            cx.notify();
        }
    }

    pub fn open_saved_request_by_id(
        &mut self,
        request_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(req) = self
            .requests
            .iter()
            .find(|r| r.id.as_str() == request_id)
            .cloned()
        {
            self.open_request_tab(&req, window, cx);
            return;
        }
        let rt = runtime(cx);
        let state = rt.state();
        if let Some(ws_id) = self.workspace_id.clone()
            && let Ok(reqs) = spanbay_desktop::core::app::request_list_impl(state, ws_id)
        {
            self.requests = reqs;
            if let Some(req) = self
                .requests
                .iter()
                .find(|r| r.id.as_str() == request_id)
                .cloned()
            {
                self.open_request_tab(&req, window, cx);
                return;
            }
        }
        if let Ok(workspaces) = spanbay_desktop::core::app::workspace_list_impl(state) {
            for ws in workspaces {
                let wid = ws.id.as_str().to_owned();
                if self.workspace_id.as_deref() == Some(wid.as_str()) {
                    continue;
                }
                if let Ok(reqs) = spanbay_desktop::core::app::request_list_impl(state, wid.clone())
                    && let Some(req) = reqs.iter().find(|r| r.id.as_str() == request_id).cloned()
                {
                    self.set_workspace(Some(wid), cx);
                    self.requests = reqs;
                    self.open_request_tab(&req, window, cx);
                    return;
                }
            }
        }
    }

    pub fn open_ai_client_draft(
        &mut self,
        draft: spanbay_desktop::core::llm::capture::ApiClientDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let req = match draft.target {
            spanbay_desktop::core::llm::capture::ApiClientTarget::Provider {
                provider_id,
                model,
            } => {
                let mut r = super::model::default_ai_request(
                    &ws_id,
                    &draft.title,
                    Some((
                        &provider_id,
                        &model,
                        draft.protocol.as_str(),
                        "/chat/completions",
                    )),
                )
                .or_else(|| {
                    Request::new(new_entity_id("req-ai"), &ws_id, draft.title.clone(), "").ok()
                });
                if let Some(ref mut req) = r
                    && !draft.body.trim().is_empty()
                {
                    req.body = spanbay_desktop::core::model::RequestBody::Json {
                        content: draft.body,
                    };
                }
                r
            }
            spanbay_desktop::core::llm::capture::ApiClientTarget::Custom { url } => {
                Request::new(new_entity_id("req-ai"), &ws_id, draft.title, url)
                    .ok()
                    .map(|mut r| {
                        r.method = spanbay_desktop::core::model::HttpMethod::Post;
                        if !draft.body.trim().is_empty() {
                            r.body = spanbay_desktop::core::model::RequestBody::Json {
                                content: draft.body,
                            };
                        }
                        r
                    })
            }
        };
        if let Some(mut r) = req {
            r.network_options = NetworkOptions::from(&self.settings.network);
            self.open_external_draft_request(r, window, cx);
        }
    }

    pub fn create_collection(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let trimmed = name.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let ws_reload = ws_id.clone();
        let submit_gen = self.modal_submit_gen;
        let input = SaveCollectionInput {
            id: new_entity_id("col"),
            workspace_id: ws_id,
            name: trimmed,
            description: String::new(),
            auth: AuthConfig::None,
            variables: Vec::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: self.collections.len() as i64,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| collection_save_impl(state, input),
            move |this, res, cx| {
                let same_modal = this.modal_submit_gen == submit_gen;
                if same_modal {
                    this.modal_submitting = false;
                }
                let same_ws = this.workspace_id.as_deref() == Some(ws_reload.as_str());
                match res {
                    Ok(col) => {
                        if same_modal {
                            this.active_modal = None;
                            this.modal_error = None;
                        }
                        if same_ws {
                            let msg = tr(cx).requests().act_created_collection(&col.name);
                            this.status_msg = Some((Tone::Success, msg));
                            if !this.collections.iter().any(|c| c.id == col.id) {
                                this.collections.push(col);
                            }
                            this.reload_workspace_no_window(ws_reload, cx);
                        }
                    }
                    Err(err) => {
                        let msg = err.message().to_owned();
                        if same_modal {
                            this.modal_error = Some(msg.clone());
                        }
                        if same_ws {
                            this.status_msg = Some((Tone::Danger, msg));
                        }
                    }
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn create_folder(
        &mut self,
        collection_id: String,
        parent_folder_id: Option<String>,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_reload) = self.workspace_id.clone() else {
            return;
        };
        let trimmed = name.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let submit_gen = self.modal_submit_gen;
        let input = SaveFolderInput {
            id: new_entity_id("fld"),
            collection_id,
            parent_folder_id,
            name: trimmed,
            description: String::new(),
            auth: AuthConfig::Inherit,
            pre_request_script: String::new(),
            test_script: String::new(),
            position: self.folders.len() as i64,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| folder_save_impl(state, input),
            move |this, res, cx| {
                let same_modal = this.modal_submit_gen == submit_gen;
                if same_modal {
                    this.modal_submitting = false;
                }
                let same_ws = this.workspace_id.as_deref() == Some(ws_reload.as_str());
                match res {
                    Ok(f) => {
                        if same_modal {
                            this.active_modal = None;
                            this.modal_error = None;
                        }
                        if same_ws {
                            let msg = tr(cx).requests().act_created_folder(&f.name);
                            this.status_msg = Some((Tone::Success, msg));
                            if !this.folders.iter().any(|x| x.id == f.id) {
                                this.folders.push(f);
                            }
                            this.reload_workspace_no_window(ws_reload, cx);
                        }
                    }
                    Err(err) => {
                        let msg = err.message().to_owned();
                        if same_modal {
                            this.modal_error = Some(msg.clone());
                        }
                        if same_ws {
                            this.status_msg = Some((Tone::Danger, msg));
                        }
                    }
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn duplicate_tree_item(&mut self, kind: TreeItemKind, id: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let copy_kind = match kind {
            TreeItemKind::Collection => CopyItemKind::Collection,
            TreeItemKind::Folder => CopyItemKind::Folder,
            TreeItemKind::Request => CopyItemKind::Request,
        };
        let target_col = match kind {
            TreeItemKind::Request => self
                .requests
                .iter()
                .find(|r| r.id.as_str() == id)
                .and_then(|r| r.collection_id.as_ref().map(|c| c.as_str().to_owned())),
            TreeItemKind::Folder => self
                .folders
                .iter()
                .find(|f| f.id.as_str() == id)
                .map(|f| f.collection_id.as_str().to_owned()),
            TreeItemKind::Collection => None,
        };
        let input = CopyItemInput {
            workspace_id: ws_id.clone(),
            target_workspace_id: ws_id,
            kind: copy_kind,
            id,
            target_collection_id: target_col,
            target_folder_id: None,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| tree_copy_impl(state, input),
            move |this, res, cx| {
                match res {
                    Ok(r) => {
                        let msg = tr(cx).requests().act_duplicated(&r.id);
                        this.status_msg = Some((Tone::Success, msg));
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn delete_tree_item(
        &mut self,
        kind: TreeItemKind,
        id: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let del_id = id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| match kind {
                TreeItemKind::Collection => collection_delete_impl(state, ws_id, id),
                TreeItemKind::Folder => folder_delete_impl(state, ws_id, id),
                TreeItemKind::Request => request_delete_impl(state, ws_id, id),
            },
            move |this, res, cx| {
                match res {
                    Ok(token) => {
                        if kind == TreeItemKind::Request {
                            for tab in &mut this.tabs {
                                if let OpenTab::Request(r) = tab
                                    && r.saved_request_id.as_deref() == Some(del_id.as_str())
                                {
                                    r.saved_request_id = None;
                                    r.saved_snapshot = None;
                                    r.dirty = true;
                                }
                            }
                        }
                        this.last_undo = Some((token, label.clone()));
                        let msg = tr(cx).requests().act_deleted(&label);
                        this.status_msg = Some((Tone::Warning, msg));
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn undo_last_delete(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some((token, label))) =
            (self.workspace_id.clone(), self.last_undo.take())
        else {
            return;
        };
        let ws_reload = ws_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| restore_deleted_impl(state, ws_id, token),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        let msg = tr(cx).requests().act_undid_delete(&label);
                        this.status_msg = Some((Tone::Success, msg));
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn rename_tree_item(
        &mut self,
        kind: TreeItemKind,
        id: String,
        new_name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let trimmed = new_name.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let ws_reload = ws_id.clone();
        match kind {
            TreeItemKind::Collection => {
                let Some(col) = self.collections.iter().find(|c| c.id == id).cloned() else {
                    return;
                };
                let vars = col
                    .variables
                    .iter()
                    .map(|v| spanbay_desktop::core::app::EnvironmentVariableInput {
                        id: Some(v.id.clone()),
                        key: v.key.clone(),
                        value: v.value.clone(),
                        local_value: v.local_value.clone(),
                        is_secret: v.is_secret,
                        enabled: v.enabled,
                        note: v.note.clone(),
                    })
                    .collect();
                let input = SaveCollectionInput {
                    id: col.id,
                    workspace_id: ws_id,
                    name: trimmed.clone(),
                    description: col.description,
                    auth: col.auth,
                    variables: vars,
                    pre_request_script: col.pre_request_script,
                    test_script: col.test_script,
                    position: col.position,
                };
                let task = spawn_blocking_into(
                    cx,
                    move |state| collection_save_impl(state, input),
                    move |this, res, cx| {
                        if res.is_ok() {
                            this.active_modal = None;
                            let msg = tr(cx).requests().act_renamed(&trimmed);
                            this.status_msg = Some((Tone::Success, msg));
                            this.reload_workspace_no_window(ws_reload, cx);
                        }
                        cx.notify();
                    },
                );
                self._tasks.push(task);
            }
            TreeItemKind::Folder => {
                let Some(f) = self.folders.iter().find(|f| f.id.as_str() == id).cloned() else {
                    return;
                };
                let input = SaveFolderInput {
                    id: f.id.as_str().to_owned(),
                    collection_id: f.collection_id.as_str().to_owned(),
                    parent_folder_id: f.parent_folder_id.map(|p| p.as_str().to_owned()),
                    name: trimmed.clone(),
                    description: f.description,
                    auth: f.auth,
                    pre_request_script: f.pre_request_script,
                    test_script: f.test_script,
                    position: f.position,
                };
                let task = spawn_blocking_into(
                    cx,
                    move |state| folder_save_impl(state, input),
                    move |this, res, cx| {
                        if res.is_ok() {
                            this.active_modal = None;
                            let msg = tr(cx).requests().act_renamed(&trimmed);
                            this.status_msg = Some((Tone::Success, msg));
                            this.reload_workspace_no_window(ws_reload, cx);
                        }
                        cx.notify();
                    },
                );
                self._tasks.push(task);
            }
            TreeItemKind::Request => {
                let Some(mut req) = self.requests.iter().find(|r| r.id.as_str() == id).cloned()
                else {
                    return;
                };
                req.name = trimmed.clone();
                let st = RequestTabState::from_request("tmp".into(), req, true);
                let input = st.to_save_input();
                let task = spawn_blocking_into(
                    cx,
                    move |state| request_save_impl(state, input),
                    move |this, res, cx| {
                        if res.is_ok() {
                            this.active_modal = None;
                            let msg = tr(cx).requests().act_renamed(&trimmed);
                            this.status_msg = Some((Tone::Success, msg));
                            this.reload_workspace_no_window(ws_reload, cx);
                        }
                        cx.notify();
                    },
                );
                self._tasks.push(task);
            }
        }
    }

    pub fn move_request_to(
        &mut self,
        request_id: String,
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let input = MoveRequestInput {
            workspace_id: ws_id,
            request_id,
            target_collection_id,
            target_folder_id,
            position: None,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| request_move_impl(state, input),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.active_modal = None;
                        let msg = tr(cx).requests().act_moved_request().into();
                        this.status_msg = Some((Tone::Success, msg));
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    // ── URL ⇄ Query Params & Path Variables Sync ─────────────────────────────

    pub fn on_url_input_changed(&mut self, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().to_string();
        if let Some(tab) = self.active_req_mut() {
            let out = sync_request_url(UrlSyncInput {
                url,
                query_params: tab.draft.query_params.clone(),
                path_variables: tab.draft.path_variables.clone(),
                edited: UrlSyncEdit::Url,
            });
            tab.draft.url = out.url;
            tab.draft.query_params = out.query_params;
            tab.draft.path_variables = out.path_variables;
            tab.recompute_dirty();
            cx.notify();
        }
    }

    pub fn sync_url_from_params(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        let next_url = url_with_query_params(&tab.draft.url, &tab.draft.query_params);
        tab.draft.url = next_url.clone();
        tab.recompute_dirty();
        self.hydrating = true;
        self.url_input
            .update(cx, |i, cx| i.set_value(next_url, window, cx));
        self.hydrating = false;
        cx.notify();
    }
}
