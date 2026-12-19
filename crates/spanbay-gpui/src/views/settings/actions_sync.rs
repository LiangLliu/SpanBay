//! Settings › Local-First Folder Sync actions: pick/reveal/unlink directory, secret-export
//! risk inspection, secret scrubbing, export now, and previewed import.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    SyncFolderKind, inspect_sync_folder, remove_secrets_from_folder, reveal_path, settings_get,
    sync_export, sync_import, sync_preview,
};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::core::sync::SyncImportOptions;
use spanbay_desktop::theme::ThemePreferences;

use crate::bridge::runtime;
use crate::ui::Tone;

use super::SettingsView;
use super::state_inputs::SettingsModal;

impl SettingsView {
    pub fn take_pending_theme_prefs(&self) -> Option<ThemePreferences> {
        self.pending_theme_prefs.take()
    }

    pub fn take_pending_back(&self) -> bool {
        self.pending_back.replace(false)
    }

    pub fn take_pending_sync_imported(&self) -> bool {
        self.pending_sync_imported.replace(false)
    }

    pub fn reveal_sync_dir(&mut self, cx: &mut Context<Self>) {
        let path = self.settings.sync.directory.trim().to_owned();
        if path.is_empty() {
            return;
        }
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| reveal_path(state, &path),
            |this, res, cx| {
                if let Err(err) = res {
                    this.set_flash(Tone::Danger, err.message().to_owned(), cx);
                }
            },
        );
    }

    pub fn pick_sync_directory(&mut self, cx: &mut Context<Self>) {
        let title = crate::ui::tr(cx)
            .settings()
            .actions_sync_choose_local_sync_folder();
        crate::ui::prompt_pick_folder(cx, Some(title.to_owned()), |this, path, cx| {
            let dir = path.to_string_lossy().to_string();
            this.patch_section(
                CoreSection::Sync,
                serde_json::json!({ "directory": dir }),
                cx,
            );
        });
    }

    pub fn clear_sync_directory(&mut self, cx: &mut Context<Self>) {
        self.patch_section(
            CoreSection::Sync,
            serde_json::json!({ "directory": "", "auto_export": false }),
            cx,
        );
    }

    pub fn toggle_sync_include_secrets(
        &mut self,
        enable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !enable {
            self.patch_section(
                CoreSection::Sync,
                serde_json::json!({ "include_secrets": false }),
                cx,
            );
            return;
        }
        let dir = self.settings.sync.directory.trim().to_owned();
        self.inputs
            .sync_secrets_confirm
            .update(cx, |i, cx| i.set_value("", window, cx));
        if dir.is_empty() {
            self.modal = Some(SettingsModal::ConfirmSyncSecrets {
                kind: SyncFolderKind::Plain,
                cloud_name: None,
                directory: String::new(),
            });
            cx.notify();
            return;
        }
        let dir_clone = dir.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| inspect_sync_folder(state, &dir_clone),
            move |this, res, cx| {
                let (kind, cloud_name) = match res {
                    Ok(info) => {
                        let k = info.kind;
                        let cn = info.cloud_name.clone();
                        this.sync_folder_info = Some(info);
                        (k, cn)
                    }
                    Err(_) => (SyncFolderKind::Plain, None),
                };
                this.modal = Some(SettingsModal::ConfirmSyncSecrets {
                    kind,
                    cloud_name,
                    directory: dir,
                });
                cx.notify();
            },
        );
    }

    pub fn confirm_sync_include_secrets(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        self.patch_section(
            CoreSection::Sync,
            serde_json::json!({ "include_secrets": true }),
            cx,
        );
    }

    pub fn remove_sync_secrets(&mut self, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        self.sync_busy = true;
        cx.notify();
        self.pending_tasks
            .spawn_blocking(cx, remove_secrets_from_folder, move |this, res, cx| {
                this.sync_busy = false;
                match res {
                    Ok(n) => {
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_sync_replaced_secrets_with_placeholders_in(n),
                            cx,
                        );
                        this.refresh_data_and_sync(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            });
    }

    pub fn export_sync_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        self.sync_busy = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            |state| sync_export(state, None),
            move |this, res, cx| {
                this.sync_busy = false;
                match res {
                    Ok(r) => {
                        let skip_note = if r.skipped_newer.is_empty() {
                            String::new()
                        } else {
                            crate::ui::tr(cx)
                                .settings()
                                .actions_sync_skipped_newer_file_s(r.skipped_newer.len())
                        };
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_sync_exported_written_removed(
                                    r.files_written,
                                    r.files_removed,
                                    skip_note,
                                ),
                            cx,
                        );
                        this.refresh_data_and_sync(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
    }

    pub fn preview_sync_import(&mut self, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        self.sync_busy = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            |state| sync_preview(state, None),
            |this, res, cx| {
                this.sync_busy = false;
                match res {
                    Ok(preview) => {
                        this.modal = Some(SettingsModal::SyncImportPreview {
                            preview,
                            apply_removals: false,
                        });
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
    }

    pub fn confirm_sync_import(&mut self, cx: &mut Context<Self>) {
        let Some(SettingsModal::SyncImportPreview {
            preview,
            apply_removals,
        }) = self.modal.take()
        else {
            return;
        };
        let opts = SyncImportOptions {
            apply_removals,
            keep_local_keys: true,
            overrides: Vec::new(),
            keep_key_providers: Vec::new(),
            preview_token: Some(preview.token),
        };
        self.sync_busy = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| sync_import(state, None, &opts),
            move |this, res, cx| {
                this.sync_busy = false;
                match res {
                    Ok(r) => {
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_sync_imported_added_updated_removed_kept(
                                    r.added,
                                    r.updated,
                                    r.removed,
                                    r.kept_local,
                                ),
                            cx,
                        );
                        let latest = settings_get(runtime(cx).state());
                        this.apply_updated_settings(latest, cx);
                        this.reload_aux(cx);
                        this.refresh_agent_mcp(cx);
                        if let Some(cat) = &this.catalog_view {
                            cat.update(cx, |v, cx| v.reload_all(cx));
                        }
                        this.refresh_data_and_sync(cx);
                        this.pending_sync_imported.set(true);
                        cx.notify();
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
    }
}
