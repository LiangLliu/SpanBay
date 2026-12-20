//! Catalog sync scheduling: interval, auto-sync toggle, manual sync, and cancel.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::Context;

static SYNC_TOKEN_SEQ: AtomicU64 = AtomicU64::new(0);
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::core::{
    app::{llm_model_catalog_config_save, llm_model_catalog_sync, settings_update},
    time,
};

use crate::bridge::runtime;
use crate::ui::Tone;

use super::CatalogSettingsView;

impl CatalogSettingsView {
    pub fn select_interval(&mut self, days: u16, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_catalog_config_save(state, days),
            move |this, res, cx| match res {
                Ok(status) => {
                    this.status = Some(status);
                    cx.notify();
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
    }

    pub fn toggle_auto_sync(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.as_ref().is_some_and(|s| s.auto_sync);
        let patch = serde_json::json!({ "providers": { "catalog_auto_refresh": next } });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSection::Ai, &patch),
            move |this, res, cx| match res {
                Ok(_) => this.load_status(cx),
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
    }

    pub fn start_sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        let seq = SYNC_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
        let token = format!("catalog-{}-{seq}", time::now_ms());
        let expected_token = token.clone();
        self.syncing = true;
        self.sync_error = None;
        self.last_sync_report = None;
        self.sync_cancel_token = Some(token.clone());
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { llm_model_catalog_sync(&state, Some(token)).await },
            move |this, res, cx| {
                if this.sync_cancel_token.as_deref() != Some(expected_token.as_str()) {
                    return;
                }
                this.syncing = false;
                this.sync_cancel_token = None;
                match res {
                    Ok(report) => {
                        this.last_sync_report = Some(report);
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        if !err.is_cancelled() {
                            let parsed = super::sync_section::parse_app_sync_error(&err);
                            let is_conflict = parsed.is_conflict;
                            this.sync_error = Some(parsed);
                            if !is_conflict {
                                this.load_status(cx);
                            }
                        }
                        cx.notify();
                    }
                }
            },
        );
    }

    pub fn cancel_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.sync_cancel_token.take() {
            runtime(cx).state().cancellations.cancel(&token);
        }
        self.syncing = false;
        cx.notify();
    }
}
