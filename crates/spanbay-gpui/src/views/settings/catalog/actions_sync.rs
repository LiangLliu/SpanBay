//! Catalog sync scheduling: interval, auto-sync toggle, manual sync, and cancel.

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    current_time_ms, llm_model_catalog_config_save_impl, llm_model_catalog_sync_impl,
    settings_update_impl,
};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

use crate::bridge::{runtime, spawn_async_into, spawn_blocking_into};
use crate::ui::Tone;

use super::CatalogSettingsView;

impl CatalogSettingsView {
    pub fn select_interval(&mut self, days: u16, cx: &mut Context<Self>) {
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_catalog_config_save_impl(state, days),
            move |this, res, cx| match res {
                Ok(status) => {
                    this.status = Some(status);
                    cx.notify();
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn toggle_auto_sync(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.as_ref().is_some_and(|s| s.auto_sync);
        let patch = serde_json::json!({ "providers": { "catalog_auto_refresh": next } });
        let task = spawn_blocking_into(
            cx,
            move |state| settings_update_impl(state, CoreSection::Ai, &patch),
            move |this, res, cx| match res {
                Ok(_) => this.load_status(cx),
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn start_sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        let token = format!("catalog-{}", current_time_ms());
        self.syncing = true;
        self.sync_error = None;
        self.last_sync_report = None;
        self.sync_cancel_token = Some(token.clone());
        cx.notify();
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_catalog_sync_impl(&state, Some(token)).await },
            move |this, res, cx| {
                this.syncing = false;
                this.sync_cancel_token = None;
                match res {
                    Ok(report) => {
                        this.last_sync_report = Some(report);
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        this.sync_error = (!err.is_cancelled()).then(|| err.message().to_owned());
                        this.load_status(cx);
                        cx.notify();
                    }
                }
            },
        );
        self._tasks.push(task);
    }

    pub fn cancel_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.sync_cancel_token.take() {
            runtime(cx).state().cancellations.cancel(&token);
        }
        self.syncing = false;
        cx.notify();
    }
}
