//! Settings mutations, validation helpers, live proxy/CA checks, and list chip mutations.

use crate::app::actions::{UNBOUND_KEY, current_shortcut_os, spec_by_id};
use crate::bridge::{runtime, spawn_async_into, spawn_blocking_into};
use crate::ui::Tone;
use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    network_ca_test_impl, network_proxy_test_impl, settings_get_impl, settings_reset_all_impl,
    settings_reset_section_impl, settings_undo_last_reset_impl, settings_update_impl,
};
use spanbay_desktop::core::model::settings::{Settings, SettingsSection as CoreSection};
use spanbay_desktop::core::proxy_url;
use spanbay_desktop::services::{FileFilter, FilePickerSpec, HostDialog as _, RfdDialog};

use super::SettingsView;
use super::state_inputs::ProxyModeChoice;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

impl SettingsView {
    pub fn set_flash(&mut self, tone: Tone, message: impl Into<String>, cx: &mut Context<Self>) {
        self.last_save_error = matches!(tone, Tone::Danger);
        self.flash = Some((tone, message.into()));
        cx.notify();
    }

    pub(crate) fn apply_updated_settings(&mut self, next: Settings, cx: &mut Context<Self>) {
        let prev_proxy = self.settings.network.proxy_url.clone();
        let prev_usage_days = self.settings.ai.providers.usage_retention_days;
        self.settings = next.clone();
        if self.settings.network.proxy_url != prev_proxy {
            self.proxy_mode = ProxyModeChoice::from_proxy_url(&self.settings.network.proxy_url);
        }
        if self.settings.ai.providers.usage_retention_days != prev_usage_days {
            self.refresh_usage_retention_preview(
                self.settings.ai.providers.usage_retention_days,
                cx,
            );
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
        let task = spawn_blocking_into(
            cx,
            move |state| settings_update_impl(state, section, &patch),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.can_undo_reset_all = false;
                        this.last_save_error = false;
                        // Re-read the authoritative store state on the UI thread so concurrent
                        // patches finishing out of order never overwrite newer commits with a
                        // stale snapshot.
                        let latest = settings_get_impl(runtime(cx).state());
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
        self._tasks.push(task);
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
        let task = spawn_blocking_into(
            cx,
            move |state| settings_reset_section_impl(state, section, keys),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.can_undo_reset_all = false;
                    if section == CoreSection::Ai {
                        this.routing_ui.field_errors.clear();
                        this.last_save_error = false;
                    }
                    let latest = settings_get_impl(runtime(cx).state());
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
        self._tasks.push(task);
    }

    pub fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.routing_ui.field_errors.clear();
        self.last_save_error = false;
        let task = spawn_blocking_into(
            cx,
            settings_reset_all_impl,
            move |this, res, cx| match res {
                Ok(_) => {
                    this.can_undo_reset_all = true;
                    this.routing_ui.field_errors.clear();
                    this.last_save_error = false;
                    let latest = settings_get_impl(runtime(cx).state());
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
            },
        );
        self._tasks.push(task);
    }

    pub fn undo_last_reset(&mut self, cx: &mut Context<Self>) {
        let task = spawn_blocking_into(cx, settings_undo_last_reset_impl, move |this, res, cx| {
            this.can_undo_reset_all = false;
            match res {
                Ok(_) => {
                    let latest = settings_get_impl(runtime(cx).state());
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
        self._tasks.push(task);
    }

    // --------------------------------------------------------- numeric commits

    pub fn commit_u64(
        &mut self,
        raw: &str,
        min: u64,
        max: u64,
        section: CoreSection,
        patch_fn: impl FnOnce(u64) -> serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Ok(val) = raw.trim().parse::<u64>() else {
            self.pending_sync_inputs = true;
            self.set_flash(
                Tone::Danger,
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_enter_a_valid_integer(min, max),
                cx,
            );
            return;
        };
        if val < min || val > max {
            self.pending_sync_inputs = true;
            self.set_flash(
                Tone::Danger,
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_value_out_of_range_must(min, max),
                cx,
            );
            return;
        }
        self.patch_section(section, patch_fn(val), cx);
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

    pub fn commit_kib(
        &mut self,
        raw: &str,
        min_kib: u64,
        max_kib: u64,
        section: CoreSection,
        field: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.commit_u64(
            raw,
            min_kib,
            max_kib,
            section,
            |v| serde_json::json!({ field: v.saturating_mul(KIB) }),
            cx,
        );
    }

    pub fn commit_mib(
        &mut self,
        raw: &str,
        min_mib: u64,
        max_mib: u64,
        section: CoreSection,
        field: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.commit_u64(
            raw,
            min_mib,
            max_mib,
            section,
            |v| serde_json::json!({ field: v.saturating_mul(MIB) }),
            cx,
        );
    }

    // --------------------------------------------------- Network proxy & CA

    pub fn select_proxy_mode(&mut self, mode: ProxyModeChoice, cx: &mut Context<Self>) {
        self.proxy_mode = mode;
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
        if raw.is_empty() {
            self.set_flash(
                Tone::Warning,
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_enter_a_proxy_url_e(),
                cx,
            );
            return;
        }
        self.proxy_mode = ProxyModeChoice::Custom;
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
        self.proxy_testing = true;
        self.proxy_test_result = None;
        cx.notify();
        let task = spawn_async_into(
            cx,
            move |state| async move { network_proxy_test_impl(&state, &target_url).await },
            |this, res, cx| {
                this.proxy_testing = false;
                match res {
                    Ok(dto) => this.proxy_test_result = Some(dto),
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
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

    pub fn pick_ca_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = FilePickerSpec {
            title: Some(
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_choose_pem_ca_bundle()
                    .to_owned(),
            ),
            filters: vec![FileFilter {
                name: "PEM / CRT".to_owned(),
                extensions: vec!["pem".into(), "crt".into(), "cer".into()],
            }],
            starting_dir: None,
        };
        let Some(path) = RfdDialog.pick_file(&spec) else {
            return;
        };
        let s = path.to_string_lossy().to_string();
        self.inputs
            .ca_bundle_path
            .update(cx, |i, cx| i.set_value(s.clone(), window, cx));
        self.ca_test_result = None;
        self.patch_section(
            CoreSection::Network,
            serde_json::json!({ "ca_bundle_path": s }),
            cx,
        );
        self.test_ca_bundle(cx);
    }

    pub fn save_ca_bundle(&mut self, cx: &mut Context<Self>) {
        let path = self
            .inputs
            .ca_bundle_path
            .read(cx)
            .value()
            .trim()
            .to_owned();
        self.ca_test_result = None;
        self.patch_section(
            CoreSection::Network,
            serde_json::json!({ "ca_bundle_path": path }),
            cx,
        );
    }

    pub fn clear_ca_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs
            .ca_bundle_path
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.ca_test_result = None;
        self.patch_section(
            CoreSection::Network,
            serde_json::json!({ "ca_bundle_path": "" }),
            cx,
        );
    }

    pub fn test_ca_bundle(&mut self, cx: &mut Context<Self>) {
        let path = self
            .inputs
            .ca_bundle_path
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if path.is_empty() {
            self.set_flash(
                Tone::Warning,
                crate::ui::tr(cx)
                    .settings()
                    .actions_core_enter_or_choose_a_ca(),
                cx,
            );
            return;
        }
        self.ca_testing = true;
        self.ca_test_result = None;
        cx.notify();
        let task = spawn_blocking_into(
            cx,
            move |_| network_ca_test_impl(&path),
            |this, res, cx| {
                this.ca_testing = false;
                match res {
                    Ok(info) => this.ca_test_result = Some(info),
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    // --------------------------------------------------- Mock extra hosts

    pub fn add_mock_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.inputs.mock_host_add.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let mut list = self.settings.mock.extra_allowed_hosts.clone();
        if !list.iter().any(|h| h.eq_ignore_ascii_case(&raw)) {
            list.push(raw);
        }
        self.inputs
            .mock_host_add
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.patch_section(
            CoreSection::Mock,
            serde_json::json!({ "extra_allowed_hosts": list }),
            cx,
        );
    }

    pub fn remove_mock_host(&mut self, idx: usize, cx: &mut Context<Self>) {
        let mut list = self.settings.mock.extra_allowed_hosts.clone();
        if idx < list.len() {
            list.remove(idx);
            self.patch_section(
                CoreSection::Mock,
                serde_json::json!({ "extra_allowed_hosts": list }),
                cx,
            );
        }
    }

    /// Explicitly clears (unbinds) a rebindable command, persisting `UNBOUND_KEY` when the
    /// command has a non-empty platform default or removing the override when optional.
    pub fn clear_shortcut_override(&mut self, spec_id: &'static str, cx: &mut Context<Self>) {
        let Some(spec) = spec_by_id(spec_id) else {
            return;
        };
        if !spec.rebindable {
            return;
        }
        let os = current_shortcut_os(cx);
        let val = if spec.default_key(os).is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(UNBOUND_KEY.to_owned())
        };
        self.shortcut_recorder = None;
        self.patch_section(
            CoreSection::Shortcuts,
            serde_json::json!({ "overrides": { spec_id: val } }),
            cx,
        );
    }

    pub fn reset_shortcut_override(&mut self, spec_id: &'static str, cx: &mut Context<Self>) {
        self.shortcut_recorder = None;
        self.patch_section(
            CoreSection::Shortcuts,
            serde_json::json!({ "overrides": { spec_id: serde_json::Value::Null } }),
            cx,
        );
    }

    pub fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcut_recorder = None;
        self.reset_section(CoreSection::Shortcuts, cx);
    }
}
