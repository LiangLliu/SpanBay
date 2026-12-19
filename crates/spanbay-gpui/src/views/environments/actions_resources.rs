//! Globals, Cookie Jar, and TLS Certificate actions for `EnvironmentsView`.

use std::path::PathBuf;

use gpui_kit::{Context, Window};

use spanbay_desktop::core::app::{
    GlobalsSaveInput, TlsCertificateDto, certificate_delete, certificate_list, certificate_save,
    cookie_jar_delete_expired, cookie_jar_delete_many, cookie_jar_export_save_suggested_filename,
    cookie_jar_export_save_to_path, cookie_jar_import, cookie_jar_import_open_file_from_path,
    cookie_jar_list, cookie_jar_restore_many, cookie_jar_update_flags, cookie_jar_update_value,
    globals_get, globals_save,
};
use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::model::WorkspaceId;
use spanbay_desktop::core::model::models::{TlsCertificateId, TlsCertificateKind};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::services::{FileFilter, FilePickerSpec, SaveFileSpec};

use super::state::{EditableVarRow, EnvironmentsView, VarEditTarget};
use super::var_row::row_to_input;
use crate::bridge::spawn_blocking_into;
use crate::ui::Tone;

impl EnvironmentsView {
    pub(super) fn sync_env_inputs(&mut self, cx: &Context<Self>) {
        if self.pending_sync {
            return;
        }
        let (cur_name, cur_proxy, ..) = self.env_draft_snapshot(cx);
        if (!cur_name.is_empty() && cur_name != self.env_draft_name)
            || cur_proxy != self.env_draft_proxy_url
        {
            if !cur_name.is_empty() {
                self.env_draft_name = cur_name;
            }
            self.env_draft_proxy_url = cur_proxy;
            self.env_dirty = true;
        }
    }
}

impl EnvironmentsView {
    pub fn reload_globals(&mut self, ws_id: String, cx: &mut Context<Self>) {
        let expected_ws = ws_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| globals_get(state, ws_id),
            move |this, res, cx| {
                this.globals_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                if let Ok(dto) = res {
                    if !this.globals_dirty {
                        this.globals_draft =
                            dto.variables.iter().map(EditableVarRow::from).collect();
                        this.refresh_dotenv_preview(VarEditTarget::WorkspaceGlobals, cx);
                    }
                    this.globals_dto = Some(dto);
                    cx.notify();
                }
            },
        );
        self.globals_task = Some(task);
    }

    pub fn save_globals(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            self.pending_transition = None;
            return;
        };
        let sent_draft = self.globals_draft.clone();
        let base_revision = self.globals_dto.as_ref().map(|g| g.revision.clone());
        let input = GlobalsSaveInput {
            workspace_id: ws_id,
            variables: self.globals_draft.iter().map(row_to_input).collect(),
            base_revision,
        };
        self.run_blocking_for_ws(
            cx,
            move |state| globals_save(state, input),
            move |this, res, cx| {
                match res {
                    Ok(dto) => {
                        if this.globals_draft == sent_draft {
                            this.globals_draft =
                                dto.variables.iter().map(EditableVarRow::from).collect();
                            this.refresh_dotenv_preview(VarEditTarget::WorkspaceGlobals, cx);
                            this.globals_dirty = false;
                        } else {
                            super::global_context::reconcile_saved_vars(
                                &mut this.globals_draft,
                                &sent_draft,
                                &dto.variables,
                            );
                            this.globals_dirty = true;
                        }
                        this.globals_dto = Some(dto);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_saved_globals()
                                .to_owned(),
                        ));
                        this.refresh_env_analysis(cx);
                        this.complete_pending_transition(this.globals_dirty, cx);
                    }
                    Err(e) => {
                        this.pending_transition = None;
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn reload_cookies(&mut self, ws_id: String, cx: &mut Context<Self>) {
        let expected_ws = ws_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| cookie_jar_list(state, ws_id),
            move |this, res, cx| {
                this.cookies_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                if let Ok(list) = res {
                    this.cookies = list;
                    if this
                        .selected_cookie_id
                        .as_deref()
                        .is_none_or(|id| !this.cookies.iter().any(|c| c.id.as_str() == id))
                    {
                        let next = this.cookies.first().map(|c| c.id.as_str().to_owned());
                        if this.selected_cookie_id != next {
                            this.selected_cookie_id = next;
                            this.pending_sync = true;
                        }
                    }
                    cx.notify();
                }
            },
        );
        self.cookies_task = Some(task);
    }

    pub fn save_cookie_value(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let val = self.cookie_edit_val.read(cx).value().to_string();
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_update_value(state, ws_id, id, val),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_updated_cookie_value()
                                .to_owned(),
                        ));
                        this.reload_cookies(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn update_cookie_flags(
        &mut self,
        id: String,
        secure: bool,
        http_only: bool,
        same_site: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_update_flags(state, ws_id, id, secure, http_only, same_site),
            move |this, res, cx| {
                match res {
                    Ok(_) => this.reload_cookies(ws_reload, cx),
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn delete_cookie(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let backup: Vec<_> = self
            .cookies
            .iter()
            .filter(|c| c.id.as_str() == id.as_str())
            .cloned()
            .collect();
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_delete_many(state, ws_id, vec![id]),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.deleted_cookies_undo = Some(backup);
                        this.reload_cookies(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn clear_all_cookies(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        if self.cookies.is_empty() {
            return;
        }
        let backup = self.cookies.clone();
        let ids: Vec<String> = self
            .cookies
            .iter()
            .map(|c| c.id.as_str().to_owned())
            .collect();
        let count = ids.len();
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_delete_many(state, ws_id, ids),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.deleted_cookies_undo = Some(backup);
                        this.selected_cookie_id = None;
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_cleared_cookie_s_undo_to(count),
                        ));
                        this.reload_cookies(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn undo_delete_cookies(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(entries)) =
            (self.workspace_id.clone(), self.deleted_cookies_undo.take())
        else {
            return;
        };
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_restore_many(state, entries),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_restored_deleted_cookie_s()
                                .to_owned(),
                        ));
                        this.reload_cookies(ws_id, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn delete_expired_cookies(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_delete_expired(state, ws_id),
            move |this, res, cx| {
                match res {
                    Ok(ids) => {
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_removed_expired_cookie_s(ids.len()),
                        ));
                        this.reload_cookies(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn add_cookie_from_modal(
        &mut self,
        secure: bool,
        http_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let domain = self.ck_domain_input.read(cx).value().trim().to_owned();
        let name = self.ck_name_input.read(cx).value().trim().to_owned();
        let value = self.ck_value_input.read(cx).value().to_string();
        let path_raw = self.ck_path_input.read(cx).value().trim().to_owned();
        let path = if path_raw.is_empty() {
            "/".to_owned()
        } else {
            path_raw
        };
        if domain.is_empty() || name.is_empty() {
            return;
        }
        let prefix = if http_only { "#HttpOnly_" } else { "" };
        let sec = if secure { "TRUE" } else { "FALSE" };
        let line = format!("{prefix}{domain}\tFALSE\t{path}\t{sec}\t0\t{name}\t{value}\n");
        let ws_reload = ws_id.clone();
        self.ck_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.ck_value_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.run_blocking_for_ws(
            cx,
            move |state| cookie_jar_import(state, ws_id, line),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.active_modal = None;
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_added_cookie()
                                .to_owned(),
                        ));
                        this.reload_cookies(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn import_cookies_file(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let spec = FilePickerSpec {
            title: None,
            filters: vec![FileFilter {
                name: "JSON / cookies.txt".to_owned(),
                extensions: vec!["json".to_owned(), "txt".to_owned()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_pick_file(cx, spec, move |this, path: PathBuf, cx| {
            let ws_reload = ws_id.clone();
            this.run_blocking_for_ws(
                cx,
                move |state| cookie_jar_import_open_file_from_path(state, ws_id, Some(path)),
                move |this, res, cx| {
                    match res {
                        Ok(r) if r.opened => {
                            this.status_msg = Some((
                                Tone::Success,
                                Tr(this.lang)
                                    .environments()
                                    .actions_resources_imported_cookie_s(r.imported_ids.len()),
                            ));
                            this.reload_cookies(ws_reload, cx);
                        }
                        Ok(_) => {}
                        Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                    }
                    cx.notify();
                },
            );
        });
    }

    pub fn export_cookies_file(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let suggested = cookie_jar_export_save_suggested_filename(&ws_id)
            .unwrap_or_else(|_| "spanbay-cookie-jar.json".to_owned());
        let spec = SaveFileSpec {
            title: None,
            file_name: Some(suggested),
            filters: vec![FileFilter {
                name: "JSON".to_owned(),
                extensions: vec!["json".to_owned()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, move |this, path: PathBuf, cx| {
            this.run_blocking_for_ws(
                cx,
                move |state| cookie_jar_export_save_to_path(state, ws_id, Some(path)),
                |this, res, cx| {
                    match res {
                        Ok(r) if r.saved => {
                            this.status_msg = Some((
                                Tone::Success,
                                Tr(this.lang)
                                    .environments()
                                    .actions_resources_exported_cookie_jar()
                                    .to_owned(),
                            ));
                        }
                        Ok(_) => {}
                        Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                    }
                    cx.notify();
                },
            );
        });
    }

    pub fn reload_certificates(&mut self, ws_id: String, cx: &mut Context<Self>) {
        let expected_ws = ws_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| certificate_list(state, ws_id),
            move |this, res, cx| {
                this.certs_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                if let Ok(certs) = res {
                    this.certificates = certs;
                    cx.notify();
                }
            },
        );
        self.certs_task = Some(task);
    }

    pub fn add_certificate(
        &mut self,
        kind: TlsCertificateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let host_pattern = self.cert_host_input.read(cx).value().trim().to_owned();
        let cert_path = self.cert_path_input.read(cx).value().trim().to_owned();
        let key_raw = self.cert_key_input.read(cx).value().trim().to_owned();
        let pass_raw = self.cert_pass_input.read(cx).value().to_string();
        if cert_path.is_empty() {
            return;
        }
        let Ok(id) = TlsCertificateId::new(prefixed_uuid("cert")) else {
            return;
        };
        let Ok(workspace_id) = WorkspaceId::new(&ws_id) else {
            return;
        };
        let dto = TlsCertificateDto {
            id,
            workspace_id,
            kind,
            host_pattern,
            cert_path,
            key_path: (!key_raw.is_empty()).then_some(key_raw),
            has_passphrase: false,
            passphrase: (!pass_raw.is_empty()).then_some(pass_raw),
            enabled: true,
        };
        self.cert_pass_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.run_blocking_for_ws(
            cx,
            move |state| certificate_save(state, dto),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.active_modal = None;
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_saved_tls_certificate()
                                .to_owned(),
                        ));
                        this.reload_certificates(ws_id, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn toggle_certificate(&mut self, mut cert: TlsCertificateDto, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        cert.enabled = !cert.enabled;
        cert.passphrase = None;
        self.run_blocking_for_ws(
            cx,
            move |state| certificate_save(state, cert),
            move |this, res, cx| {
                match res {
                    Ok(_) => this.reload_certificates(ws_id, cx),
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn delete_certificate(&mut self, cert_id: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| certificate_delete(state, ws_id, cert_id),
            move |this, res, cx| {
                this.active_modal = None;
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_resources_deleted_tls_certificate()
                                .to_owned(),
                        ));
                        this.reload_certificates(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
