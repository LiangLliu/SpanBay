//! File picker, preview, commit, and sanitized/plaintext export actions for `ImportExportModal`.

use std::path::PathBuf;

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::postman_export_filename;
use spanbay_desktop::core::app::{
    UndoToken, collection_import_text_impl, environment_export_impl, environment_import_text_impl,
    import_preview_impl, postman_export_save_to_path_impl, postman_import_text_impl,
    request_curl_import_impl,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::services::{FileFilter, FilePickerSpec, SaveFileSpec};

use crate::bridge::spawn_blocking_into;
use crate::ui::{Tone, tr};

use super::import_export::{ImportExportModal, ImportExportOutcome};

impl ImportExportModal {
    pub fn pick_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = FilePickerSpec {
            title: None,
            filters: vec![FileFilter {
                name: "JSON / YAML / HAR / Text".to_owned(),
                extensions: vec![
                    "json".into(),
                    "yaml".into(),
                    "yml".into(),
                    "har".into(),
                    "txt".into(),
                    "env".into(),
                ],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_pick_file_in(window, cx, spec, |this, path, window, cx| {
            this.load_import_file(path, window, cx);
        });
    }

    fn load_import_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let win = window.window_handle();
        let path_str = path.to_string_lossy().into_owned();
        let task = spawn_blocking_into(
            cx,
            move |_| {
                spanbay_desktop::core::app::read_capped(
                    &path,
                    spanbay_desktop::core::app::MAX_IMPORT_FILE_BYTES,
                    "import file",
                )
                .map(|text| {
                    let fmt = guess_import_format(&path_str, &text);
                    (fmt, text)
                })
            },
            move |this, res, cx| match res {
                Ok((fmt, text)) => {
                    this.io_format = fmt;
                    let _ = win.update(cx, |_, window, cx| {
                        this.payload_input
                            .update(cx, |s, cx| s.set_value(text, window, cx));
                    });
                    this.run_io_preview(cx);
                }
                Err(e) => {
                    this.status_note = Some((Tone::Danger, e.to_string()));
                    cx.notify();
                }
            },
        );
        self.preview_task = Some(task);
    }

    pub fn run_io_preview(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let payload = self.payload_input.read(cx).value().to_string();
        if payload.trim().is_empty() {
            return;
        }
        let fmt = self.io_format.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| import_preview_impl(state, ws_id, fmt, payload),
            |this, res, cx| {
                match res {
                    Ok(prev) => {
                        this.io_preview = Some(prev);
                        this.status_note = None;
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self.preview_task = Some(task);
    }

    pub fn run_io_import(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let payload = self.payload_input.read(cx).value().to_string();
        if payload.trim().is_empty() {
            return;
        }
        let fmt = self.io_format.clone();
        let conflict = self.io_conflict;
        let u = tr(cx).utility();

        // cURL opens directly as an unsaved request draft in Requests (docs/product.md §1).
        if fmt == "curl" {
            match request_curl_import_impl(ws_id, payload) {
                Ok(req) => {
                    self.io_preview = None;
                    self.pending_outcome
                        .set(Some(ImportExportOutcome::OpenCurlDraft {
                            request: Box::new(req),
                            message: u.io_opened_curl_draft().to_owned(),
                        }));
                    self.dismissed.set(true);
                }
                Err(err) => {
                    self.status_note = Some((Tone::Danger, err.message().to_owned()));
                }
            }
            cx.notify();
            return;
        }

        self.run_blocking(
            cx,
            move |state| -> Result<(String, Option<UndoToken>), AppError> {
                match fmt.as_str() {
                    "postman" => {
                        let res = postman_import_text_impl(state, ws_id, payload, conflict)?;
                        Ok((u.io_imported_postman(res.request_count), res.undo_token))
                    }
                    "environment" => {
                        let env = environment_import_text_impl(state, ws_id, payload, conflict)?;
                        Ok((u.io_imported_env(env.name), None))
                    }
                    other => {
                        let res = collection_import_text_impl(
                            state,
                            ws_id,
                            other.to_owned(),
                            payload,
                            conflict,
                        )?;
                        Ok((u.io_imported_col(res.request_count), res.undo_token))
                    }
                }
            },
            |this, res, cx| {
                match res {
                    Ok((message, undo_token)) => {
                        this.io_preview = None;
                        this.pending_outcome
                            .set(Some(ImportExportOutcome::WorkspaceImported {
                                message,
                                undo_token,
                            }));
                        this.dismissed.set(true);
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn export_collection(&mut self, include_secrets: bool, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(col_id)) =
            (self.workspace_id.clone(), self.io_export_col_id.clone())
        else {
            return;
        };
        let suggested = self
            .collections
            .iter()
            .find(|collection| collection.id.as_str() == col_id)
            .map(|collection| postman_export_filename(&collection.name))
            .unwrap_or_else(|| "collection.postman_collection.json".to_owned());
        let spec = SaveFileSpec {
            title: None,
            file_name: Some(suggested),
            filters: vec![FileFilter {
                name: "JSON".to_owned(),
                extensions: vec!["json".into()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, move |this, path, cx| {
            this.export_collection_to(ws_id, col_id, include_secrets, path, cx);
        });
    }

    fn export_collection_to(
        &mut self,
        ws_id: String,
        col_id: String,
        include_secrets: bool,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let env_id = self.active_env_id.clone();
        self.run_blocking(
            cx,
            move |state| {
                postman_export_save_to_path_impl(
                    state,
                    ws_id,
                    col_id,
                    env_id,
                    include_secrets,
                    Some(path),
                )
            },
            |this, res, cx| {
                match res {
                    Ok(r) if r.saved => {
                        this.pending_outcome
                            .set(Some(ImportExportOutcome::Exported {
                                message: tr(cx).utility().io_exported_col().to_owned(),
                            }));
                        this.dismissed.set(true);
                    }
                    Ok(_) => {}
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn export_environment(&mut self, include_secrets: bool, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(env_id)) =
            (self.workspace_id.clone(), self.io_export_env_id.clone())
        else {
            return;
        };
        let name = self
            .environments
            .iter()
            .find(|e| e.id == env_id)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "environment".to_owned());
        let spec = SaveFileSpec {
            title: None,
            file_name: Some(format!("{name}.postman_environment.json")),
            filters: vec![FileFilter {
                name: "JSON".to_owned(),
                extensions: vec!["json".into()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, move |this, path, cx| {
            this.export_environment_to(ws_id, env_id, include_secrets, path, cx);
        });
    }

    fn export_environment_to(
        &mut self,
        ws_id: String,
        env_id: String,
        include_secrets: bool,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.run_blocking(
            cx,
            move |state| {
                let json = environment_export_impl(state, ws_id, env_id, include_secrets)?;
                spanbay_desktop::core::platform::write_private_file(&path, json)
                    .map_err(|e| AppError::io(e.to_string()))
            },
            |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.pending_outcome
                            .set(Some(ImportExportOutcome::Exported {
                                message: tr(cx).utility().io_exported_env().to_owned(),
                            }));
                        this.dismissed.set(true);
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}

fn guess_import_format(path: &str, text: &str) -> String {
    let p_low = path.to_ascii_lowercase();
    let trimmed = text.trim_start();
    if trimmed.starts_with("curl ") || trimmed.starts_with("curl\t") {
        return "curl".to_owned();
    }
    if p_low.ends_with(".har") || (trimmed.contains("\"log\"") && trimmed.contains("\"entries\"")) {
        return "har".to_owned();
    }
    if trimmed.contains("\"openapi\"")
        || trimmed.contains("\"swagger\"")
        || trimmed.starts_with("openapi:")
        || p_low.ends_with(".yaml")
        || p_low.ends_with(".yml")
    {
        return "openapi".to_owned();
    }
    if trimmed.contains("_postman_variable_scope") {
        return "environment".to_owned();
    }
    if trimmed.contains("\"_type\": \"export\"") || trimmed.contains("\"_type\":\"export\"") {
        return "insomnia".to_owned();
    }
    if trimmed.contains("\"v\":")
        && trimmed.contains("\"requests\"")
        && trimmed.contains("\"folders\"")
    {
        return "hoppscotch".to_owned();
    }
    "postman".to_owned()
}
