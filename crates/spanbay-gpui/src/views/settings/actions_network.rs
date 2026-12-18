//! CA bundle management, Mock extra allowed hosts, and keyboard shortcut override mutations.
//!
//! Split out of `actions_core.rs` to keep every view file well within the 600 non-test line budget.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::network_ca_test;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::services::{FileFilter, FilePickerSpec};
use spanbay_desktop::shortcuts::{UNBOUND_KEY, spec_by_id};

use crate::app::actions::current_shortcut_os;
use crate::ui::Tone;

use super::SettingsView;

impl SettingsView {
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
        crate::ui::prompt_pick_file_in(window, cx, spec, |this, path, window, cx| {
            let s = path.to_string_lossy().to_string();
            this.inputs
                .ca_bundle_path
                .update(cx, |i, cx| i.set_value(s.clone(), window, cx));
            this.ca_test_gen = this.ca_test_gen.wrapping_add(1);
            this.ca_testing = false;
            this.ca_test_result = None;
            this.patch_section(
                CoreSection::Network,
                serde_json::json!({ "ca_bundle_path": s }),
                cx,
            );
            this.test_ca_bundle(cx);
        });
    }

    pub fn save_ca_bundle(&mut self, cx: &mut Context<Self>) {
        let path = self
            .inputs
            .ca_bundle_path
            .read(cx)
            .value()
            .trim()
            .to_owned();
        self.ca_test_gen = self.ca_test_gen.wrapping_add(1);
        self.ca_testing = false;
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
        self.ca_test_gen = self.ca_test_gen.wrapping_add(1);
        self.ca_testing = false;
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
        self.ca_test_gen = self.ca_test_gen.wrapping_add(1);
        let generation = self.ca_test_gen;
        self.ca_testing = true;
        self.ca_test_result = None;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |_| network_ca_test(&path),
            move |this, res, cx| {
                if this.ca_test_gen != generation {
                    return;
                }
                this.ca_testing = false;
                match res {
                    Ok(info) => this.ca_test_result = Some(info),
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
                cx.notify();
            },
        );
    }

    // Mock extra hosts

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
