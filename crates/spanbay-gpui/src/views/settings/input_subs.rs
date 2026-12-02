//! Input auto-save subscriptions (`Blur` / `PressEnter`) and page-level default reset helpers
//! for [`SettingsView`], keeping [`super::SettingsView`] free of redundant per-field Apply buttons
//! and matching the prototype's instant-save Settings behavior.

use gpui_kit::{Context, Entity, Subscription, Window};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::state::SettingsSection;
use spanbay_desktop::theme::{AccentChoice, PaletteId, SyntaxThemeId};

use crate::ui::{InputEvent, InputState};

use super::SettingsView;
use super::state_inputs::{ProxyModeChoice, SettingsInputs, masked_custom_proxy};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

/// Subscribes every numeric/text field in [`SettingsInputs`] to commit on `Blur` or `PressEnter`,
/// avoiding redundant Apply buttons while skipping no-op writes when unchanged.
pub(super) fn subscribe_core_inputs(
    inputs: &SettingsInputs,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> Vec<Subscription> {
    let mut subs = Vec::with_capacity(28);

    // Helper for standard u64 numeric settings fields.
    macro_rules! sub_u64 {
        ($field:expr, $cur:expr, $min:expr, $max:expr, $sec:expr, $patch:expr) => {
            subs.push(cx.subscribe(&$field, |this, ent, ev: &InputEvent, cx| {
                if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let raw = ent.read(cx).value().to_string();
                let current: u64 = ($cur)(this);
                if raw.trim().parse::<u64>().ok() == Some(current) {
                    return;
                }
                this.commit_u64(&raw, $min, $max, $sec, $patch, cx);
            }));
        };
    }

    // Request Defaults › HTTP Transport & Editor
    sub_u64!(
        inputs.req_timeout_ms,
        |s: &SettingsView| s.settings.network.timeout_ms,
        1,
        3_600_000,
        CoreSection::Network,
        |n| serde_json::json!({ "timeout_ms": n })
    );
    sub_u64!(
        inputs.req_retry_count,
        |s: &SettingsView| u64::from(s.settings.network.retry_count),
        0,
        10,
        CoreSection::Network,
        |n| serde_json::json!({ "retry_count": n })
    );
    sub_u64!(
        inputs.req_max_redirects,
        |s: &SettingsView| u64::from(s.settings.network.max_redirects),
        0,
        50,
        CoreSection::Network,
        |n| serde_json::json!({ "max_redirects": n })
    );
    sub_u64!(
        inputs.ed_tab_size,
        |s: &SettingsView| u64::from(s.settings.editor.tab_size),
        1,
        8,
        CoreSection::Editor,
        |n| serde_json::json!({ "tab_size": n })
    );

    // Request Defaults › Response & Large Body Thresholds
    subs.push(cx.subscribe(
        &inputs.resp_body_cap_mib,
        |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let raw = ent.read(cx).value().to_string();
            let cur = (this.settings.data.response_body_cap_bytes / MIB).max(1);
            if raw.trim().parse::<u64>().ok() == Some(cur) {
                return;
            }
            this.commit_mib(
                &raw,
                1,
                512,
                CoreSection::Data,
                "response_body_cap_bytes",
                cx,
            );
        },
    ));
    subs.push(
        cx.subscribe(&inputs.resp_inline_kib, |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let raw = ent.read(cx).value().to_string();
            let cur = this.settings.data.inline_threshold_bytes / KIB;
            if raw.trim().parse::<u64>().ok() == Some(cur) {
                return;
            }
            this.commit_kib(
                &raw,
                1,
                65_536,
                CoreSection::Data,
                "inline_threshold_bytes",
                cx,
            );
        }),
    );
    subs.push(cx.subscribe(
        &inputs.resp_preview_kib,
        |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let raw = ent.read(cx).value().to_string();
            let cur = this.settings.data.preview_bytes / KIB;
            if raw.trim().parse::<u64>().ok() == Some(cur) {
                return;
            }
            this.commit_kib(&raw, 1, 65_536, CoreSection::Data, "preview_bytes", cx);
        },
    ));

    // Network › Custom Proxy URL, No-Proxy Enter-to-add, CA Bundle Path
    subs.push(
        cx.subscribe(&inputs.proxy_url, |this, ent, ev: &InputEvent, cx| {
            let is_enter = matches!(ev, InputEvent::PressEnter { .. });
            if !is_enter && !matches!(ev, InputEvent::Blur) {
                return;
            }
            if this.proxy_mode != ProxyModeChoice::Custom {
                return;
            }
            let raw = ent.read(cx).value().trim().to_owned();
            if raw.is_empty() {
                if is_enter {
                    this.save_custom_proxy(cx);
                }
                return;
            }
            if raw == masked_custom_proxy(&this.settings.network.proxy_url) {
                return;
            }
            this.save_custom_proxy(cx);
        }),
    );
    subs.push(cx.subscribe_in(
        &inputs.no_proxy_add,
        window,
        |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.add_no_proxy_entry(window, cx);
            }
        },
    ));
    subs.push(
        cx.subscribe(&inputs.ca_bundle_path, |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let raw = ent.read(cx).value().trim().to_owned();
            if raw == this.settings.network.ca_bundle_path.trim() {
                return;
            }
            this.save_ca_bundle(cx);
        }),
    );

    // Mock Defaults & Extra Hosts Enter-to-add
    sub_u64!(
        inputs.mock_first_port,
        |s: &SettingsView| u64::from(s.settings.mock.first_port),
        1024,
        65_535,
        CoreSection::Mock,
        |n| serde_json::json!({ "first_port": n })
    );
    sub_u64!(
        inputs.mock_latency_ms,
        |s: &SettingsView| s.settings.mock.default_latency_ms,
        0,
        60_000,
        CoreSection::Mock,
        |n| serde_json::json!({ "default_latency_ms": n })
    );
    sub_u64!(
        inputs.mock_log_capacity,
        |s: &SettingsView| u64::from(s.settings.mock.log_capacity),
        10,
        5_000,
        CoreSection::Mock,
        |n| serde_json::json!({ "log_capacity": n })
    );
    subs.push(cx.subscribe_in(
        &inputs.mock_host_add,
        window,
        |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.add_mock_host(window, cx);
            }
        },
    ));

    // Data & Sync › History Retention
    sub_u64!(
        inputs.history_retention,
        |s: &SettingsView| u64::from(s.settings.data.history_retention),
        10,
        100_000,
        CoreSection::Data,
        |n| serde_json::json!({ "history_retention": n })
    );

    // Routing & Failover › Gateway Retries, Timeouts, Circuit Breaker & Probing
    sub_u64!(
        inputs.gw_max_retries,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.max_retries),
        0,
        10,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "max_retries": n } })
    );
    sub_u64!(
        inputs.gw_first_byte_s,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.first_byte_timeout_s),
        1,
        600,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "first_byte_timeout_s": n } })
    );
    sub_u64!(
        inputs.gw_idle_s,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.idle_timeout_s),
        1,
        3_600,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "idle_timeout_s": n } })
    );
    sub_u64!(
        inputs.gw_cb_threshold,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.circuit_failure_threshold),
        1,
        100,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "circuit_failure_threshold": n } })
    );
    sub_u64!(
        inputs.gw_cb_window_s,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.circuit_window_s),
        1,
        3_600,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "circuit_window_s": n } })
    );
    sub_u64!(
        inputs.gw_cb_open_s,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.circuit_open_s),
        5,
        3_600,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "circuit_open_s": n } })
    );
    sub_u64!(
        inputs.gw_cb_open_max_s,
        |s: &SettingsView| u64::from(s.settings.ai.gateway.circuit_open_max_s),
        5,
        86_400,
        CoreSection::Ai,
        |n| serde_json::json!({ "gateway": { "circuit_open_max_s": n } })
    );
    sub_u64!(
        inputs.prov_probe_concurrency,
        |s: &SettingsView| u64::from(s.settings.ai.providers.probe_concurrency),
        1,
        16,
        CoreSection::Ai,
        |n| serde_json::json!({ "providers": { "probe_concurrency": n } })
    );
    sub_u64!(
        inputs.prov_probe_timeout_s,
        |s: &SettingsView| u64::from(s.settings.ai.providers.probe_timeout_s),
        5,
        300,
        CoreSection::Ai,
        |n| serde_json::json!({ "providers": { "probe_timeout_s": n } })
    );
    subs.push(cx.subscribe(
        &inputs.prov_test_prompt,
        |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let prompt = ent.read(cx).value().to_string();
            if prompt == this.settings.ai.providers.default_test_prompt {
                return;
            }
            this.patch_section(
                CoreSection::Ai,
                serde_json::json!({ "providers": { "default_test_prompt": prompt } }),
                cx,
            );
        },
    ));

    // Advanced › Script Sandbox & Console/Test Budgets
    sub_u64!(
        inputs.adv_loop_limit,
        |s: &SettingsView| s.settings.advanced.script_loop_iteration_limit,
        1_000,
        100_000_000,
        CoreSection::Advanced,
        |n| serde_json::json!({ "script_loop_iteration_limit": n })
    );
    sub_u64!(
        inputs.adv_recursion_limit,
        |s: &SettingsView| s.settings.advanced.script_recursion_limit as u64,
        16,
        4_096,
        CoreSection::Advanced,
        |n| serde_json::json!({ "script_recursion_limit": n })
    );
    sub_u64!(
        inputs.adv_send_requests,
        |s: &SettingsView| u64::from(s.settings.advanced.script_max_send_requests),
        0,
        1_000,
        CoreSection::Advanced,
        |n| serde_json::json!({ "script_max_send_requests": n })
    );
    sub_u64!(
        inputs.adv_console_entries,
        |s: &SettingsView| u64::from(s.settings.advanced.console_max_entries),
        10,
        100_000,
        CoreSection::Advanced,
        |n| serde_json::json!({ "console_max_entries": n })
    );
    subs.push(cx.subscribe(
        &inputs.adv_console_msg_kib,
        |this, ent, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                return;
            }
            let raw = ent.read(cx).value().to_string();
            let cur = (u64::from(this.settings.advanced.console_max_message_bytes) / KIB).max(1);
            if raw.trim().parse::<u64>().ok() == Some(cur) {
                return;
            }
            this.commit_kib(
                &raw,
                1,
                4_096,
                CoreSection::Advanced,
                "console_max_message_bytes",
                cx,
            );
        },
    ));
    sub_u64!(
        inputs.adv_test_results,
        |s: &SettingsView| u64::from(s.settings.advanced.max_test_results),
        10,
        100_000,
        CoreSection::Advanced,
        |n| serde_json::json!({ "max_test_results": n })
    );

    subs
}

/// Returns `true` when the page exposes a header-level "Restore page defaults…" action.
#[must_use]
pub const fn can_reset_page(section: SettingsSection) -> bool {
    !matches!(
        section,
        SettingsSection::About
            | SettingsSection::Catalog
            | SettingsSection::Memory
            | SettingsSection::Mcp
            | SettingsSection::Personalization
    )
}

impl SettingsView {
    /// Restores every setting owned by `section` to its factory default without affecting other
    /// pages or local workspace data / sync folder bindings.
    pub fn reset_page_defaults(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = |list: &[&str]| Some(list.iter().map(|s| (*s).to_owned()).collect());
        match section {
            SettingsSection::General => self.reset_section(CoreSection::General, cx),
            SettingsSection::Appearance => {
                self.theme_prefs.palette = PaletteId::Slate;
                self.theme_prefs.accent = AccentChoice::FollowPalette;
                self.theme_prefs.syntax_theme = SyntaxThemeId::default();
                self.sync_accent_hex_input(window, cx);
                self.pending_theme_prefs.set(Some(self.theme_prefs));
                self.reset_section(CoreSection::Appearance, cx);
            }
            SettingsSection::Shortcuts => self.reset_all_shortcuts(cx),
            SettingsSection::Requests => {
                self.reset_keys(
                    CoreSection::Network,
                    keys(&[
                        "timeout_ms",
                        "retry_count",
                        "http_version",
                        "follow_redirects",
                        "max_redirects",
                        "verify_tls",
                    ]),
                    cx,
                );
                self.reset_section(CoreSection::Editor, cx);
                self.reset_keys(
                    CoreSection::Data,
                    keys(&[
                        "response_body_cap_bytes",
                        "inline_threshold_bytes",
                        "preview_bytes",
                    ]),
                    cx,
                );
            }
            SettingsSection::Network => {
                self.proxy_test_result = None;
                self.ca_test_result = None;
                self.reset_keys(
                    CoreSection::Network,
                    keys(&["proxy_url", "no_proxy", "ca_bundle_path"]),
                    cx,
                );
            }
            SettingsSection::Mock => self.reset_section(CoreSection::Mock, cx),
            SettingsSection::Data => {
                self.chat_retention_preview = None;
                self.reset_keys(
                    CoreSection::Data,
                    keys(&["history_retention", "chat_retention_days"]),
                    cx,
                );
            }
            SettingsSection::Agent => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "agent.default_target",
                        "agent.fallbacks.main",
                        "agent.default_effort",
                        "agent.default_workspace",
                        "agent.auto_title",
                        "agent.prompt_cache",
                        "agent.auto_compact",
                        "agent.compact_threshold_pct",
                        "agent.keep_recent_turns",
                        "agent.max_tool_iterations",
                        "agent.max_concurrent_runs",
                        "agent.cost_cap_usd",
                        "agent.cost_cap_cny",
                        "agent.max_run_tokens",
                        "agent.wrap_up_last_step",
                        "agent.max_image_mb",
                        "agent.max_file_mb",
                    ]),
                    cx,
                );
            }
            SettingsSection::Subagents => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "agent.max_subagents",
                        "agent.role_models",
                        "agent.fallbacks.fast",
                        "agent.fallbacks.deep",
                        "agent.fallbacks.vision",
                    ]),
                    cx,
                );
            }
            SettingsSection::Tools => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "search.backend",
                        "search.searxng_base_url",
                        "search.use_duckduckgo",
                    ]),
                    cx,
                );
            }
            SettingsSection::Permissions => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "agent.default_permission_mode",
                        "agent.approval_timeout_s",
                        "agent.shell_timeout_s",
                        "agent.blocked_commands",
                        "agent.shell_env_passthrough",
                    ]),
                    cx,
                );
            }
            SettingsSection::Skills => {
                self.reset_keys(CoreSection::Ai, keys(&["agent.skill_dirs"]), cx);
            }
            SettingsSection::Routing => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "gateway.max_retries",
                        "gateway.first_byte_timeout_s",
                        "gateway.idle_timeout_s",
                        "gateway.circuit_failure_threshold",
                        "gateway.circuit_window_s",
                        "gateway.circuit_open_s",
                        "gateway.circuit_open_max_s",
                        "providers.probe_concurrency",
                        "providers.probe_timeout_s",
                        "providers.default_test_prompt",
                    ]),
                    cx,
                );
            }
            SettingsSection::Usage => {
                self.reset_keys(
                    CoreSection::Ai,
                    keys(&[
                        "providers.usage_retention_days",
                        "providers.balance_refresh_min",
                    ]),
                    cx,
                );
            }
            SettingsSection::Advanced => self.reset_section(CoreSection::Advanced, cx),
            SettingsSection::About
            | SettingsSection::Catalog
            | SettingsSection::Memory
            | SettingsSection::Mcp
            | SettingsSection::Personalization => {}
        }
    }
}

#[allow(dead_code)]
fn _assert_input_entity(_: &Entity<InputState>) {}
