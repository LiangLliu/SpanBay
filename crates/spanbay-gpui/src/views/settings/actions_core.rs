//! Settings mutations, validation helpers, live proxy/CA checks, and list chip mutations.

use crate::bridge::runtime;
use crate::ui::Tone;
use gpui_kit::{Context, EntityId, Window};
use spanbay_desktop::core::app::{
    network_proxy_test, settings_get, settings_reset_all, settings_reset_section,
    settings_undo_last_reset, settings_update,
};
use spanbay_desktop::core::model::settings::{Settings, SettingsSection as CoreSection};
use spanbay_desktop::core::proxy_url;

use super::SettingsView;
use super::state_inputs::ProxyModeChoice;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

impl SettingsView {
    pub fn set_flash(&mut self, tone: Tone, message: impl Into<String>, cx: &mut Context<Self>) {
        self.last_save_error = matches!(tone, Tone::Danger);
        // Success is transient feedback (toast); only lasting states stay as a page banner.
        if tone == Tone::Success {
            self.flash = None;
            crate::ui::push_toast(spanbay_desktop::state::ToastKind::Success, message, cx);
        } else {
            self.flash = Some((tone, message.into()));
        }
        cx.notify();
    }

    pub(crate) fn apply_updated_settings(&mut self, next: Settings, cx: &mut Context<Self>) {
        let prev_proxy = self.settings.network.proxy_url.clone();
        let prev_ca = self.settings.network.ca_bundle_path.clone();
        let prev_usage_days = self.settings.ai.providers.usage_retention_days;
        let prev_sync_dir = self.settings.sync.directory.clone();
        self.settings = next.clone();
        if self.settings.network.proxy_url != prev_proxy {
            self.proxy_mode = ProxyModeChoice::from_proxy_url(&self.settings.network.proxy_url);
            self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
            self.proxy_testing = false;
            self.proxy_test_result = None;
        }
        if self.settings.network.ca_bundle_path != prev_ca {
            self.ca_test_gen = self.ca_test_gen.wrapping_add(1);
            self.ca_testing = false;
            self.ca_test_result = None;
        }
        if self.settings.ai.providers.usage_retention_days != prev_usage_days {
            self.refresh_usage_retention_preview(
                self.settings.ai.providers.usage_retention_days,
                cx,
            );
        }
        if self.settings.sync.directory != prev_sync_dir {
            if self.settings.sync.directory.trim().is_empty() {
                self.sync_folder_info = None;
            }
            self.refresh_data_and_sync(cx);
        }
        self.pending_sync_inputs = true;
        if let Some(ag) = &self.agent_view {
            ag.update(cx, |v, cx| {
                v.sync_from_external_settings(next.clone(), cx);
            });
        }
        if let Some(cat) = &self.catalog_view {
            cat.update(cx, |v, cx| {
                v.sync_from_settings(&next, cx);
            });
        }
    }

    pub fn patch_section(
        &mut self,
        section: CoreSection,
        patch: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, section, &patch),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.can_undo_reset_all = false;
                        this.last_save_error = false;
                        // Re-read the authoritative store state on the UI thread so concurrent
                        // patches finishing out of order never overwrite newer commits with a
                        // stale snapshot.
                        let latest = settings_get(runtime(cx).state());
                        this.apply_updated_settings(latest, cx);
                    }
                    Err(err) => {
                        this.pending_sync_inputs = true;
                        this.set_flash(
                            Tone::Danger,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_core_save_failed(err.message()),
                            cx,
                        );
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn reset_section(&mut self, section: CoreSection, cx: &mut Context<Self>) {
        self.reset_keys(section, None, cx);
    }

    pub fn reset_keys(
        &mut self,
        section: CoreSection,
        keys: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        if section == CoreSection::Ai {
            self.routing_ui.field_errors.clear();
            self.last_save_error = false;
        }
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_reset_section(state, section, keys),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.can_undo_reset_all = false;
                    if section == CoreSection::Ai {
                        this.routing_ui.field_errors.clear();
                        this.last_save_error = false;
                    }
                    let latest = settings_get(runtime(cx).state());
                    this.apply_updated_settings(latest, cx);
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_core_restored_defaults_for_this_section(),
                        cx,
                    );
                }
                Err(err) => {
                    this.set_flash(Tone::Danger, err.message().to_owned(), cx);
                }
            },
        );
    }

    pub fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.routing_ui.field_errors.clear();
        self.last_save_error = false;
        self.pending_tasks
            .spawn_blocking(cx, settings_reset_all, move |this, res, cx| match res {
                Ok(_) => {
                    this.can_undo_reset_all = true;
                    this.routing_ui.field_errors.clear();
                    this.last_save_error = false;
                    let latest = settings_get(runtime(cx).state());
                    this.apply_updated_settings(latest, cx);
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_core_all_settings_restored_to_defaults(),
                        cx,
                    );
                }
                Err(err) => {
                    this.set_flash(Tone::Danger, err.message().to_owned(), cx);
                }
            });
    }

    pub fn undo_last_reset(&mut self, cx: &mut Context<Self>) {
        self.pending_tasks
            .spawn_blocking(cx, settings_undo_last_reset, move |this, res, cx| {
                this.can_undo_reset_all = false;
                match res {
                    Ok(_) => {
                        let latest = settings_get(runtime(cx).state());
                        this.apply_updated_settings(latest, cx);
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_core_undid_last_reset_all(),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.set_flash(Tone::Warning, err.message().to_owned(), cx);
                    }
                }
            });
    }

    // Numeric commits

    /// Validates a numeric field. Errors stay inline under the field and keep the user's draft;
    /// a valid value clears the error and is written.
    #[expect(
        clippy::too_many_arguments,
        reason = "a settings field commit carries its input, bounds, section, key and context"
    )]
    pub fn commit_u64(
        &mut self,
        input: EntityId,
        raw: &str,
        min: u64,
        max: u64,
        section: CoreSection,
        patch_fn: impl FnOnce(u64) -> serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let s = crate::ui::tr(cx).settings();
        let error = match raw.trim().parse::<u64>() {
            Err(_) => Some(s.actions_core_enter_a_valid_integer(min, max)),
            Ok(val) if val < min || val > max => {
                Some(s.actions_core_value_out_of_range_must(min, max))
            }
            Ok(val) => {
                self.inputs.field_errors.remove(&input);
                self.patch_section(section, patch_fn(val), cx);
                None
            }
        };
        if let Some(err) = error {
            self.inputs.field_errors.insert(input, err);
            self.last_save_error = true;
        }
        cx.notify();
    }

    pub(crate) fn clear_field_error(&mut self, input: EntityId, cx: &mut Context<Self>) {
        if self.inputs.field_errors.remove(&input).is_some() {
            self.last_save_error = !self.inputs.field_errors.is_empty();
            cx.notify();
        }
    }

    /// Leaving a page drops its invalid drafts: inputs re-sync from stored settings and a toast
    /// says so.
    pub(crate) fn revert_invalid_fields(&mut self, cx: &mut Context<Self>) {
        if self.inputs.field_errors.is_empty() && self.routing_ui.field_errors.is_empty() {
            return;
        }
        self.inputs.field_errors.clear();
        self.routing_ui.field_errors.clear();
        self.last_save_error = false;
        self.pending_sync_inputs = true;
        let msg = crate::ui::tr(cx).settings().field_reverted();
        crate::ui::push_toast(spanbay_desktop::state::ToastKind::Warning, msg, cx);
    }

    /// Validates a `Settings › Calls & Failover` numeric field and records errors inline on the row
    /// rather than relying on an off-screen top flash banner.
    pub fn commit_routing_u64(
        &mut self,
        field_key: &'static str,
        raw: &str,
        min: u64,
        max: u64,
        patch_fn: impl FnOnce(u64) -> serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let s = crate::ui::tr(cx).settings();
        let Ok(val) = raw.trim().parse::<u64>() else {
            self.routing_ui
                .field_errors
                .insert(field_key, s.actions_core_enter_a_valid_integer(min, max));
            self.last_save_error = true;
            cx.notify();
            return;
        };
        if val < min || val > max {
            self.routing_ui
                .field_errors
                .insert(field_key, s.actions_core_value_out_of_range_must(min, max));
            self.last_save_error = true;
            cx.notify();
            return;
        }
        let gw = &self.settings.ai.gateway;
        if field_key == "gateway.circuit_open_s" && val > u64::from(gw.circuit_open_max_s) {
            self.routing_ui.field_errors.insert(
                field_key,
                s.page_routing_err_open_gt_max(gw.circuit_open_max_s),
            );
            self.last_save_error = true;
            cx.notify();
            return;
        }
        if field_key == "gateway.circuit_open_max_s" && val < u64::from(gw.circuit_open_s) {
            self.routing_ui
                .field_errors
                .insert(field_key, s.page_routing_err_max_lt_open(gw.circuit_open_s));
            self.last_save_error = true;
            cx.notify();
            return;
        }
        self.routing_ui.field_errors.remove(field_key);
        if field_key == "gateway.circuit_open_s" {
            self.routing_ui
                .field_errors
                .remove("gateway.circuit_open_max_s");
        } else if field_key == "gateway.circuit_open_max_s" {
            self.routing_ui
                .field_errors
                .remove("gateway.circuit_open_s");
        }
        self.last_save_error = !self.routing_ui.field_errors.is_empty();
        self.patch_section(CoreSection::Ai, patch_fn(val), cx);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a settings field commit carries its input, bounds, section, key and context"
    )]
    pub fn commit_kib(
        &mut self,
        input: EntityId,
        raw: &str,
        min_kib: u64,
        max_kib: u64,
        section: CoreSection,
        field: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.commit_u64(
            input,
            raw,
            min_kib,
            max_kib,
            section,
            |v| serde_json::json!({ field: v.saturating_mul(KIB) }),
            cx,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a settings field commit carries its input, bounds, section, key and context"
    )]
    pub fn commit_mib(
        &mut self,
        input: EntityId,
        raw: &str,
        min_mib: u64,
        max_mib: u64,
        section: CoreSection,
        field: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.commit_u64(
            input,
            raw,
            min_mib,
            max_mib,
            section,
            |v| serde_json::json!({ field: v.saturating_mul(MIB) }),
            cx,
        );
    }

    // Network proxy & CA

    pub fn select_proxy_mode(&mut self, mode: ProxyModeChoice, cx: &mut Context<Self>) {
        self.proxy_mode = mode;
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        self.proxy_testing = false;
        self.proxy_test_result = None;
        match mode {
            ProxyModeChoice::System => {
                self.patch_section(
                    CoreSection::Network,
                    serde_json::json!({ "proxy_url": "" }),
                    cx,
                );
            }
            ProxyModeChoice::Direct => {
                self.patch_section(
                    CoreSection::Network,
                    serde_json::json!({ "proxy_url": proxy_url::DIRECT }),
                    cx,
                );
            }
            ProxyModeChoice::Custom => {
                cx.notify();
            }
        }
    }

    pub fn save_custom_proxy(&mut self, cx: &mut Context<Self>) {
        let raw = self.inputs.proxy_url.read(cx).value().trim().to_owned();
        let id = self.inputs.proxy_url.entity_id();
        if raw.is_empty() {
            // Custom mode needs a URL: keep the stored proxy and say so under the field.
            let msg = crate::ui::tr(cx)
                .settings()
                .actions_core_enter_a_proxy_url_e();
            self.inputs.field_errors.insert(id, msg.to_owned());
            self.last_save_error = true;
            cx.notify();
            return;
        }
        self.inputs.field_errors.remove(&id);
        self.proxy_mode = ProxyModeChoice::Custom;
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        self.proxy_testing = false;
        self.proxy_test_result = None;
        self.patch_section(
            CoreSection::Network,
            serde_json::json!({ "proxy_url": raw }),
            cx,
        );
    }

    pub fn test_proxy_connection(&mut self, cx: &mut Context<Self>) {
        if self.proxy_testing {
            return;
        }
        let target_url = match self.proxy_mode {
            ProxyModeChoice::System => String::new(),
            ProxyModeChoice::Direct => proxy_url::DIRECT.to_owned(),
            ProxyModeChoice::Custom => self.inputs.proxy_url.read(cx).value().trim().to_owned(),
        };
        if self.proxy_mode == ProxyModeChoice::Custom && target_url.is_empty() {
            self.set_flash(
                Tone::Warning,
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_enter_a_custom_proxy_url(),
                cx,
            );
            return;
        }
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        let generation = self.proxy_test_gen;
        self.proxy_testing = true;
        self.proxy_test_result = None;
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { network_proxy_test(&state, &target_url).await },
            move |this, res, cx| {
                if this.proxy_test_gen != generation {
                    return;
                }
                this.proxy_testing = false;
                match res {
                    Ok(dto) => this.proxy_test_result = Some(dto),
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
    }

    pub fn add_no_proxy_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.inputs.no_proxy_add.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let mut list = self.settings.network.no_proxy.clone();
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !list.iter().any(|x| x.eq_ignore_ascii_case(item)) {
                list.push(item.to_owned());
            }
        }
        self.inputs
            .no_proxy_add
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.patch_section(
            CoreSection::Network,
            serde_json::json!({ "no_proxy": list }),
            cx,
        );
    }

    pub fn remove_no_proxy_entry(&mut self, idx: usize, cx: &mut Context<Self>) {
        let mut list = self.settings.network.no_proxy.clone();
        if idx < list.len() {
            list.remove(idx);
            self.patch_section(
                CoreSection::Network,
                serde_json::json!({ "no_proxy": list }),
                cx,
            );
        }
    }
}
