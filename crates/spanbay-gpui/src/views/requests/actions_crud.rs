//! Collection/Folder/Request CRUD, duplicate, delete + undo, rename, move,
//! and URL <-> Query/Path sync.

use gpui_kit::{Context, Window};

use spanbay_desktop::core::app::{
    CopyItemInput, CopyItemKind, MoveRequestInput, SaveCollectionInput, SaveFolderInput,
    collection_delete, collection_save, folder_delete, folder_save, request_delete, request_move,
    request_save, restore_deleted, tree_copy,
};
use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::model::AuthConfig;
use spanbay_desktop::core::model::url_sync::{
    UrlSyncEdit, UrlSyncInput, sync_request_url, url_with_query_params,
};

use super::RequestsView;
use super::model::{OpenTab, RequestTabState, TreeItemKind};
use crate::ui::{Tone, tr};

impl RequestsView {
    pub fn set_active_environment(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        if self.active_env_id != env_id {
            self.active_env_id = env_id;
            self.reload_resolved_vars(cx);
            cx.notify();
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
            id: prefixed_uuid("col"),
            workspace_id: ws_id,
            name: trimmed,
            description: String::new(),
            auth: AuthConfig::None,
            variables: Vec::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: self.collections.len() as i64,
        };
        self.run_blocking(
            cx,
            move |state| collection_save(state, input),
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
                            crate::ui::push_toast(
                                spanbay_desktop::state::ToastKind::Success,
                                msg,
                                cx,
                            );
                            if !this.collections.iter().any(|c| c.id == col.id) {
                                this.collections.push(col);
                                this.sidebar_cache.borrow_mut().invalidate();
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
            id: prefixed_uuid("fld"),
            collection_id,
            parent_folder_id,
            name: trimmed,
            description: String::new(),
            auth: AuthConfig::Inherit,
            pre_request_script: String::new(),
            test_script: String::new(),
            position: self.folders.len() as i64,
        };
        self.run_blocking(
            cx,
            move |state| folder_save(state, input),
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
                            crate::ui::push_toast(
                                spanbay_desktop::state::ToastKind::Success,
                                msg,
                                cx,
                            );
                            if !this.folders.iter().any(|x| x.id == f.id) {
                                this.folders.push(f);
                                this.rebuild_tree_index();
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
                .and_then(|r| r.collection_id.clone()),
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
        self.run_blocking(
            cx,
            move |state| tree_copy(state, input),
            move |this, res, cx| {
                match res {
                    Ok(r) => {
                        let msg = tr(cx).requests().act_duplicated(&r.id);
                        crate::ui::push_toast(spanbay_desktop::state::ToastKind::Success, msg, cx);
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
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
        self.run_blocking(
            cx,
            move |state| match kind {
                TreeItemKind::Collection => collection_delete(state, ws_id, id),
                TreeItemKind::Folder => folder_delete(state, ws_id, id),
                TreeItemKind::Request => request_delete(state, ws_id, id),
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
    }

    pub fn undo_last_delete(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some((token, label))) =
            (self.workspace_id.clone(), self.last_undo.take())
        else {
            return;
        };
        let ws_reload = ws_id.clone();
        self.run_blocking(
            cx,
            move |state| restore_deleted(state, ws_id, token),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        let msg = tr(cx).requests().act_undid_delete(&label);
                        crate::ui::push_toast(spanbay_desktop::state::ToastKind::Success, msg, cx);
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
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
                self.run_blocking(
                    cx,
                    move |state| collection_save(state, input),
                    move |this, res, cx| {
                        match res {
                            Ok(_) => {
                                this.active_modal = None;
                                let msg = tr(cx).requests().act_renamed(&trimmed);
                                crate::ui::push_toast(
                                    spanbay_desktop::state::ToastKind::Success,
                                    msg,
                                    cx,
                                );
                                this.reload_workspace_no_window(ws_reload, cx);
                            }
                            Err(err) => {
                                this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                            }
                        }
                        cx.notify();
                    },
                );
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
                self.run_blocking(
                    cx,
                    move |state| folder_save(state, input),
                    move |this, res, cx| {
                        match res {
                            Ok(_) => {
                                this.active_modal = None;
                                let msg = tr(cx).requests().act_renamed(&trimmed);
                                crate::ui::push_toast(
                                    spanbay_desktop::state::ToastKind::Success,
                                    msg,
                                    cx,
                                );
                                this.reload_workspace_no_window(ws_reload, cx);
                            }
                            Err(err) => {
                                this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                            }
                        }
                        cx.notify();
                    },
                );
            }
            TreeItemKind::Request => {
                let name_for_save = trimmed.clone();
                self.run_blocking(
                    cx,
                    move |state| {
                        let Some(mut req) =
                            spanbay_desktop::core::app::request_get(state, &ws_id, &id)?
                        else {
                            return Ok(None);
                        };
                        req.name = name_for_save;
                        let input =
                            RequestTabState::from_request("tmp".into(), req, true).to_save_input();
                        request_save(state, input).map(Some)
                    },
                    move |this, res, cx| {
                        match res {
                            Ok(Some(saved)) => {
                                if this.active_req().is_some_and(|t| {
                                    t.saved_request_id.as_deref() == Some(saved.id.as_str())
                                }) {
                                    this.snapshot_active_tab(cx);
                                }
                                this.upsert_sidebar_request(&saved);
                                for tab_entry in &mut this.tabs {
                                    if let OpenTab::Request(tab) = tab_entry
                                        && tab.saved_request_id.as_deref()
                                            == Some(saved.id.as_str())
                                    {
                                        tab.revision = saved.revision.clone();
                                        tab.draft.name.clone_from(&saved.name);
                                        tab.draft.revision = saved.revision.clone();
                                        if let Some(snap) = &mut tab.saved_snapshot {
                                            snap.name.clone_from(&saved.name);
                                            snap.revision = saved.revision.clone();
                                        }
                                        tab.recompute_dirty();
                                        if this.active_tab_id.as_deref()
                                            == Some(tab.tab_id.as_str())
                                        {
                                            this.pending_name_hydrate = true;
                                        }
                                    }
                                }
                                this.persist_tab_session(cx);
                                this.active_modal = None;
                                let msg = tr(cx).requests().act_renamed(&trimmed);
                                crate::ui::push_toast(
                                    spanbay_desktop::state::ToastKind::Success,
                                    msg,
                                    cx,
                                );
                                this.reload_workspace_no_window(ws_reload, cx);
                            }
                            Ok(None) => {}
                            Err(err) => {
                                this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                            }
                        }
                        cx.notify();
                    },
                );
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
        self.run_blocking(
            cx,
            move |state| request_move(state, input),
            move |this, res, cx| {
                match res {
                    Ok(moved) => {
                        if let Some(request) = moved.as_ref() {
                            this.upsert_sidebar_request(request);
                        }
                        this.active_modal = None;
                        let msg = tr(cx).requests().act_moved_request();
                        crate::ui::push_toast(spanbay_desktop::state::ToastKind::Success, msg, cx);
                        this.reload_workspace_no_window(ws_reload, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    // URL ⇄ Query Params & Path Variables Sync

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
