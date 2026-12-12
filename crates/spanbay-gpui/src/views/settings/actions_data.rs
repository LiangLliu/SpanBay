//! Settings › Data storage usage, reveal, backup, compaction, attachment/capture cleanup,
//! and chat retention actions.

use gpui_kit::Context;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::core::{
    app::{
        ClearAttachmentsOptions, chat_retention_apply_impl, chat_retention_preview_impl,
        clear_attachments_impl, clear_captured_bodies_impl, data_backup_impl, data_compact_impl,
        inspect_sync_folder_impl, llm_usage_prune_now_impl, llm_usage_retention_preview_impl,
        reveal_path_impl, storage_usage_impl, sync_status_impl,
    },
    time,
};
use spanbay_desktop::services::{FileFilter, SaveFileSpec};

use crate::bridge::spawn_blocking_into;
use crate::ui::Tone;

use super::SettingsView;
use super::state_inputs::{SettingsModal, format_bytes};

impl SettingsView {
    pub(super) fn run_blocking<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }

    pub(super) fn run_async<T: Send + 'static, Fut: Future<Output = T> + Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(spanbay_desktop::core::app::AppState) -> Fut + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.pending_tasks.spawn_async(cx, work, done);
    }

    /// Refreshes storage usage, sync status/risk, and chat/usage retention previews.
    pub fn refresh_data_and_sync(&mut self, cx: &mut Context<Self>) {
        self.storage_loading = true;
        cx.notify();
        let retention_days = u32::from(self.settings.data.chat_retention_days);
        let usage_days = self.settings.ai.providers.usage_retention_days;
        self.data_refresh_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let usage = storage_usage_impl(state).ok();
                let data_dir = state
                    .data_dirs()
                    .map(|d| d.root.to_string_lossy().into_owned());
                let sync = sync_status_impl(state);
                let folder_info = if sync.directory.trim().is_empty() {
                    None
                } else {
                    inspect_sync_folder_impl(state, &sync.directory).ok()
                };
                let preview = if retention_days > 0 {
                    chat_retention_preview_impl(state, retention_days)
                        .ok()
                        .map(|p| p.chats)
                } else {
                    None
                };
                let usage_prev = llm_usage_retention_preview_impl(state, usage_days)
                    .ok()
                    .map(|p| (p.rows_to_delete, p.table_bytes));
                (usage, data_dir, sync, folder_info, preview, usage_prev)
            },
            |this, (usage, data_dir, sync, folder_info, preview, usage_prev), cx| {
                this.data_refresh_task = None;
                this.storage_loading = false;
                this.storage_usage = usage;
                this.data_dir_path = data_dir;
                this.sync_status = Some(sync);
                this.sync_folder_info = folder_info;
                this.chat_retention_preview = preview;
                this.usage_retention_preview = usage_prev;
                cx.notify();
            },
        ));
    }

    pub fn refresh_usage_retention_preview(&mut self, days: u16, cx: &mut Context<Self>) {
        self.usage_preview_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                llm_usage_retention_preview_impl(state, days)
                    .ok()
                    .map(|p| (p.rows_to_delete, p.table_bytes))
            },
            |this, prev, cx| {
                this.usage_preview_task = None;
                this.usage_retention_preview = prev;
                cx.notify();
            },
        ));
    }

    pub fn select_usage_retention_days(&mut self, days: u16, cx: &mut Context<Self>) {
        self.patch_section(
            CoreSection::Ai,
            serde_json::json!({ "providers": { "usage_retention_days": days } }),
            cx,
        );
        self.refresh_usage_retention_preview(days, cx);
    }

    pub fn prune_usage_now(&mut self, cx: &mut Context<Self>) {
        if self.data_busy {
            return;
        }
        self.data_busy = true;
        cx.notify();
        self.run_blocking(cx, llm_usage_prune_now_impl, |this, res, cx| {
            this.data_busy = false;
            match res {
                Ok(rows) => {
                    let s = crate::ui::tr(cx).settings();
                    let msg = if rows > 0 {
                        s.page_usage_pruned_rows(rows)
                    } else {
                        s.page_usage_nothing_to_prune().to_owned()
                    };
                    this.set_flash(Tone::Success, msg, cx);
                    this.refresh_data_and_sync(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            }
        });
    }

    pub fn reveal_data_dir(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.data_dir_path.clone() else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| reveal_path_impl(state, &path),
            |this, res, cx| {
                if let Err(err) = res {
                    this.set_flash(Tone::Danger, err.message().to_owned(), cx);
                }
            },
        );
    }

    pub fn backup_database(&mut self, cx: &mut Context<Self>) {
        if self.data_busy {
            return;
        }
        let spec = SaveFileSpec {
            title: Some(
                crate::ui::tr(cx)
                    .settings()
                    .actions_data_back_up_spanbay_database()
                    .to_owned(),
            ),
            file_name: Some("spanbay-backup.db".to_owned()),
            filters: vec![FileFilter {
                name: "SQLite Database".to_owned(),
                extensions: vec!["db".into(), "sqlite".into()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, |this, dest, cx| this.backup_database_to(dest, cx));
    }

    fn backup_database_to(&mut self, dest: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.data_busy {
            return;
        }
        self.data_busy = true;
        cx.notify();
        self.run_blocking(
            cx,
            move |state| data_backup_impl(state, &dest),
            move |this, res, cx| {
                this.data_busy = false;
                match res {
                    Ok(dto) => {
                        let vault_note = if dto.secrets_path.is_some() {
                            crate::ui::tr(cx)
                                .settings()
                                .actions_data_including_sidecar_0600_plaintext_secrets()
                        } else {
                            ""
                        };
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx).settings().actions_data_backed_up_to(
                                format_bytes(dto.bytes),
                                dto.path,
                                vault_note,
                            ),
                            cx,
                        );
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
    }

    pub fn compact_database(&mut self, cx: &mut Context<Self>) {
        if self.data_busy {
            return;
        }
        self.data_busy = true;
        cx.notify();
        self.run_blocking(cx, data_compact_impl, move |this, res, cx| {
            this.data_busy = false;
            match res {
                Ok(dto) => {
                    let saved = dto.before_bytes.saturating_sub(dto.after_bytes);
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_data_database_compacted_reclaimed(
                                format_bytes(dto.before_bytes),
                                format_bytes(dto.after_bytes),
                                format_bytes(saved),
                            ),
                        cx,
                    );
                    this.refresh_data_and_sync(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            }
        });
    }

    pub fn preview_clear_attachments(
        &mut self,
        older_than_days: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        if self.data_busy {
            return;
        }
        self.data_busy = true;
        cx.notify();
        self.run_blocking(
            cx,
            move |state| {
                clear_attachments_impl(
                    state,
                    ClearAttachmentsOptions {
                        older_than_days,
                        dry_run: true,
                    },
                )
            },
            move |this, res, cx| {
                this.data_busy = false;
                match res {
                    Ok(report) => {
                        this.modal = Some(SettingsModal::ConfirmClearAttachments {
                            older_than_days,
                            report,
                        });
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
    }

    pub fn confirm_clear_attachments(
        &mut self,
        older_than_days: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.data_busy = true;
        cx.notify();
        self.run_blocking(
            cx,
            move |state| {
                clear_attachments_impl(
                    state,
                    ClearAttachmentsOptions {
                        older_than_days,
                        dry_run: false,
                    },
                )
            },
            move |this, res, cx| {
                this.data_busy = false;
                match res {
                    Ok(report) => {
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_data_removed_attachment_blob_s_freed(
                                    report.removed,
                                    format_bytes(report.freed_bytes),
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

    pub fn request_clear_captured_bodies(&mut self, cx: &mut Context<Self>) {
        let (count, bytes) = self
            .storage_usage
            .map(|u| (u.captured_bodies_count, u.captured_bodies_bytes))
            .unwrap_or((0, 0));
        self.modal = Some(SettingsModal::ConfirmClearCapturedBodies { count, bytes });
        cx.notify();
    }

    pub fn confirm_clear_captured_bodies(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        self.data_busy = true;
        cx.notify();
        self.run_async(
            cx,
            |state| async move { clear_captured_bodies_impl(&state).await },
            move |this, res, cx| {
                this.data_busy = false;
                match res {
                    Ok(report) => {
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_data_cleared_captured_bodies(
                                    report.removed,
                                    format_bytes(report.freed_bytes),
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

    pub fn select_chat_retention_days(&mut self, days: u16, cx: &mut Context<Self>) {
        self.patch_section(
            CoreSection::Data,
            serde_json::json!({ "chat_retention_days": days }),
            cx,
        );
        if days == 0 {
            self.chat_preview_task = None;
            self.chat_retention_preview = None;
            cx.notify();
            return;
        }
        let d = u32::from(days);
        self.chat_preview_task = Some(spawn_blocking_into(
            cx,
            move |state| chat_retention_preview_impl(state, d),
            |this, res, cx| {
                this.chat_preview_task = None;
                if let Ok(dto) = res {
                    this.chat_retention_preview = Some(dto.chats);
                    cx.notify();
                }
            },
        ));
    }

    pub fn apply_chat_retention_now(&mut self, cx: &mut Context<Self>) {
        let days = u32::from(self.settings.data.chat_retention_days);
        if days == 0 || self.data_busy {
            return;
        }
        self.data_busy = true;
        cx.notify();
        self.run_blocking(
            cx,
            move |state| chat_retention_apply_impl(state, days, time::now_ms()),
            move |this, res, cx| {
                this.data_busy = false;
                match res {
                    Ok(deleted) => {
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_data_deleted_expired_chat_s_pinned(deleted),
                            cx,
                        );
                        this.refresh_data_and_sync(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
    }
}
