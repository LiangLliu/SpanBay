//! Navigation, Form/JSON draft synchronization, command-line auto-splitting, and validation
//! for `McpSettingsView`.

use std::collections::BTreeMap;

use gpui_kit::{AppContext as _, Context, Window};
use spanbay_desktop::core::model::agent::AgentMcpServer;
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::core::{
    agent::mcp::AgentMcpServerView,
    model::agent::mcp::{McpTransportConfig, mask_secret_last4},
};
use spanbay_desktop::state::DEFAULT_MCP_TIMEOUT_S;
use spanbay_desktop::state::{
    McpEditMode, McpPageRoute, McpTransportKind, export_detail_editor_json, format_command_display,
    is_secret_placeholder, join_args_display, parse_mcp_detail_json, parse_mcp_editor_json,
    try_auto_split_command,
};

use crate::ui::InputState;

use super::{KvInputRow, McpSettingsView};

/// Default inert single-server JSON snippet matching `mcp-redesign.js::SAMPLE_SINGLE_JSON`.
pub(super) const SAMPLE_SINGLE_JSON: &str = "{\n  \"my-mcp-server\": {\n    \"type\": \"stdio\",\n    \"command\": \"npx\",\n    \"args\": [\n      \"-y\",\n      \"@modelcontextprotocol/server-memory\"\n    ]\n  }\n}";

/// Default prefilled HTTP/SSE headers JSON snippet matching `mcp-redesign.js` (`New` page).
pub(super) const DEFAULT_HEADERS_JSON: &str = "{\n  \"Authorization\": \"Bearer your-token\"\n}";
impl McpSettingsView {
    // ── Navigation ───────────────────────────────────────────────────────────

    pub fn go_list(&mut self, cx: &mut Context<Self>) {
        self.route = McpPageRoute::List;
        self.field_errors.clear();
        self.json_error = None;
        self.json_preview = None;
        self.testing_id = None;
        self.test_error = None;
        self.tools_page = 0;
        self.logs_open = false;
        self.logs_page = 0;
        self.notify_parent(cx);
        cx.notify();
    }

    pub fn open_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.route = McpPageRoute::New;
        self.edit_mode = McpEditMode::Form;
        self.testing_id = None;
        self.test_error = None;
        self.clear_form_fields(window, cx);
        self.validate_json_live(cx);
        self.notify_parent(cx);
        cx.notify();
    }

    pub fn open_new_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.route = McpPageRoute::New;
        self.edit_mode = McpEditMode::Json;
        self.testing_id = None;
        self.test_error = None;
        self.clear_form_fields(window, cx);
        self.validate_json_live(cx);
        self.notify_parent(cx);
        cx.notify();
    }

    pub fn open_detail(&mut self, server_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sv) = self
            .servers
            .iter()
            .find(|s| s.server.id == server_id)
            .cloned()
        {
            if self.testing_id.as_deref() != Some(server_id.as_str()) {
                self.testing_id = None;
            }
            self.route = McpPageRoute::Detail(server_id.clone());
            self.edit_mode = McpEditMode::Form;
            self.tools_page = 0;
            self.logs_open = false;
            self.logs_page = 0;
            self.test_error = None;
            self.populate_form_from_server(&sv, window, cx);
            self.refresh_logs(server_id, cx);
            self.notify_parent(cx);
            cx.notify();
        }
    }

    fn clear_form_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transport = McpTransportKind::Stdio;
        self.auto_split_notice = false;
        self.env_open = false;
        self.headers_open = false;
        self.preserved_cwd = None;
        self.field_errors.clear();
        self.last_command_len = 0;
        self.json_error = None;
        self.json_preview = None;
        self.json_secret_masks.clear();
        self.env_rows.clear();
        self.header_rows.clear();
        self.suppress_cmd_split = true;
        for inp in [
            &self.name_input,
            &self.timeout_input,
            &self.command_input,
            &self.args_input,
            &self.url_input,
        ] {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.url_input.update(cx, |s, cx| {
            s.set_placeholder("https://mcp.example.com/mcp", window, cx);
        });
        self.headers_json_input
            .update(cx, |s, cx| s.set_value(DEFAULT_HEADERS_JSON, window, cx));
        self.json_input
            .update(cx, |s, cx| s.set_value(SAMPLE_SINGLE_JSON, window, cx));
        self.suppress_cmd_split = false;
    }

    fn populate_form_from_server(
        &mut self,
        sv: &AgentMcpServerView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_form_fields(window, cx);
        self.transport = McpTransportKind::from_config(&sv.server.transport);
        let timeout_str = self
            .timeouts
            .get(&sv.server.id)
            .filter(|&&secs| secs != DEFAULT_MCP_TIMEOUT_S)
            .map(u32::to_string)
            .unwrap_or_default();
        self.suppress_cmd_split = true;
        self.name_input
            .update(cx, |s, cx| s.set_value(sv.server.name.clone(), window, cx));
        self.timeout_input
            .update(cx, |s, cx| s.set_value(timeout_str, window, cx));
        let url_ph = if self.transport == McpTransportKind::Sse {
            "https://mcp.example.com/sse"
        } else {
            "https://mcp.example.com/mcp"
        };
        self.url_input
            .update(cx, |s, cx| s.set_placeholder(url_ph, window, cx));
        match &sv.server.transport {
            McpTransportConfig::Stdio {
                command,
                args,
                env,
                cwd,
                ..
            } => {
                let display_cmd = format_command_display(command);
                self.last_command_len = display_cmd.len();
                self.preserved_cwd = cwd.clone();
                self.command_input
                    .update(cx, |s, cx| s.set_value(display_cmd, window, cx));
                self.args_input
                    .update(cx, |s, cx| s.set_value(join_args_display(args), window, cx));
                for (k, v) in env {
                    let row = self.make_kv_row(k, v, sv, "KEY", "value", window, cx);
                    self.env_rows.push(row);
                }
                self.env_open = !self.env_rows.is_empty();
                self.headers_open = false;
            }
            McpTransportConfig::Http { url, headers }
            | McpTransportConfig::Sse { url, headers } => {
                self.url_input
                    .update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                for (k, v) in headers {
                    let row = self.make_kv_row(k, v, sv, "Authorization", "Bearer ...", window, cx);
                    self.header_rows.push(row);
                }
                self.headers_open = !self.header_rows.is_empty();
                self.env_open = false;
                if !self.has_masked_header_rows() {
                    let pretty = if headers.is_empty() {
                        String::new()
                    } else {
                        serde_json::to_string_pretty(headers).unwrap_or_default()
                    };
                    self.headers_json_input
                        .update(cx, |s, cx| s.set_value(pretty, window, cx));
                }
            }
        }
        self.suppress_cmd_split = false;

        let (single_json, secret_masks) = export_detail_editor_json(sv, &self.timeouts);
        self.json_secret_masks = secret_masks;
        self.json_input
            .update(cx, |s, cx| s.set_value(single_json, window, cx));
        self.validate_json_live(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_kv_row(
        &mut self,
        key: &str,
        val: &str,
        sv: &AgentMcpServerView,
        key_ph: &'static str,
        val_ph: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> KvInputRow {
        let id = self.next_row_id;
        self.next_row_id = self.next_row_id.wrapping_add(1);
        let key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(key_ph)
                .default_value(key.to_owned())
        });
        let (val_input, saved_mask, kept_placeholder) = if is_secret_placeholder(val) {
            let mask = sv
                .secret_hints
                .get(key)
                .map(|h| mask_secret_last4(&h.hint))
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "••••".to_owned());
            (
                cx.new(|cx| InputState::new(window, cx).placeholder(val_ph)),
                Some(mask),
                Some(val.to_owned()),
            )
        } else {
            (
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(val_ph)
                        .default_value(val.to_owned())
                }),
                None,
                None,
            )
        };
        let saved_key = saved_mask.as_ref().map(|_| key.to_owned());
        KvInputRow {
            id,
            key_input,
            val_input,
            saved_mask,
            saved_key,
            kept_placeholder,
        }
    }

    // ── Form controls ────────────────────────────────────────────────────────

    pub fn set_transport(
        &mut self,
        kind: McpTransportKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.transport == kind {
            return;
        }
        self.transport = kind;
        self.auto_split_notice = false;
        self.field_errors.remove("command");
        self.field_errors.remove("url");
        self.field_errors.remove("headers");
        let ph = if kind == McpTransportKind::Sse {
            "https://mcp.example.com/sse"
        } else {
            "https://mcp.example.com/mcp"
        };
        self.url_input
            .update(cx, |s, cx| s.set_placeholder(ph, window, cx));
        cx.notify();
    }

    pub fn switch_edit_mode(
        &mut self,
        mode: McpEditMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.edit_mode == mode {
            return;
        }
        self.edit_mode = mode;
        if mode == McpEditMode::Json {
            self.validate_json_live(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_env_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.env_open = !self.env_open;
        if self.env_open && self.env_rows.is_empty() {
            self.add_env_row(window, cx);
            return;
        }
        cx.notify();
    }

    pub(super) fn toggle_headers_open(&mut self, cx: &mut Context<Self>) {
        self.headers_open = !self.headers_open;
        self.field_errors.remove("headers");
        cx.notify();
    }

    pub(super) fn has_masked_header_rows(&self) -> bool {
        self.header_rows.iter().any(|r| r.saved_mask.is_some())
    }

    pub(super) fn handle_command_changed(
        &mut self,
        force_split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.suppress_cmd_split {
            return;
        }
        let raw = self.command_input.read(cx).value().to_string();
        let delta = raw.len().saturating_sub(self.last_command_len);
        self.last_command_len = raw.len();
        // Only auto-split mid-edit on multi-character pastes (`delta > 1`); char-by-char
        // typing splits cleanly on Blur, PressEnter, or Save without scrambling the caret.
        if !force_split && delta <= 1 {
            if self.auto_split_notice {
                self.auto_split_notice = false;
            }
            cx.notify();
            return;
        }
        if let Some((cmd, args)) = try_auto_split_command(&raw) {
            let cmd_len = cmd.len();
            cx.defer_in(window, move |this, window, cx| {
                this.suppress_cmd_split = true;
                this.last_command_len = cmd_len;
                this.command_input
                    .update(cx, |s, cx| s.set_value(cmd, window, cx));
                let existing_args = this.args_input.read(cx).value().trim().to_owned();
                let merged_args = if existing_args.is_empty() {
                    args
                } else {
                    format!("{args} {existing_args}")
                };
                this.args_input.update(cx, |s, cx| {
                    s.set_value(merged_args, window, cx);
                    s.focus(window, cx);
                });
                this.suppress_cmd_split = false;
                this.auto_split_notice = true;
                this.field_errors.remove("command");
                cx.notify();
            });
        } else {
            if !force_split {
                self.auto_split_notice = false;
            }
            cx.notify();
        }
    }

    pub(super) fn validate_json_live(&mut self, cx: &mut Context<Self>) {
        let raw = self.json_input.read(cx).value().to_string();
        let s = crate::ui::tr(cx).settings();
        if raw.trim().is_empty() {
            self.json_error = Some(s.mcp_err_json_empty().to_owned());
            self.json_preview = None;
            cx.notify();
            return;
        }
        let existing: Vec<AgentMcpServer> = self.servers.iter().map(|v| v.server.clone()).collect();
        if let McpPageRoute::Detail(open_id) = &self.route
            && let Some(open_srv) = self
                .servers
                .iter()
                .find(|v| v.server.id == *open_id)
                .map(|v| &v.server)
        {
            match parse_mcp_detail_json(&raw, open_srv, &existing, &self.json_secret_masks) {
                Ok(entry) => {
                    self.json_error = None;
                    self.json_preview = Some((1, entry.server.name));
                }
                Err(err) => {
                    self.json_error = Some(format_mcp_json_error(&raw, err.message(), cx));
                    self.json_preview = None;
                }
            }
        } else {
            match parse_mcp_editor_json(&raw, &existing, true) {
                Ok(parsed) => {
                    let sep = if crate::ui::active_language(cx) == Language::ZhCn {
                        "、"
                    } else {
                        ", "
                    };
                    let names = if parsed.entries.len() == 1 {
                        Ok(parsed.entries[0].server.name.clone())
                    } else {
                        super::json_order::detected_names(&raw, sep)
                    };
                    match names {
                        Ok(names) => {
                            self.json_error = None;
                            self.json_preview = Some((parsed.entries.len(), names));
                        }
                        Err(err) => {
                            self.json_error =
                                Some(format_mcp_json_error(&raw, &err.to_string(), cx));
                            self.json_preview = None;
                        }
                    }
                }
                Err(err) => {
                    self.json_error = Some(format_mcp_json_error(&raw, err.message(), cx));
                    self.json_preview = None;
                }
            }
        }
        cx.notify();
    }

    pub fn add_env_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_row_id;
        self.next_row_id = self.next_row_id.wrapping_add(1);
        let sh = crate::ui::tr(cx).shared();
        let key_input = cx.new(|cx| InputState::new(window, cx).placeholder(sh.key()));
        let val_input = cx.new(|cx| InputState::new(window, cx).placeholder(sh.value()));
        self.env_rows.push(KvInputRow {
            id,
            key_input,
            val_input,
            saved_mask: None,
            saved_key: None,
            kept_placeholder: None,
        });
        self.env_open = true;
        cx.notify();
    }

    fn kv_rows_mut(&mut self, is_env: bool) -> &mut Vec<KvInputRow> {
        if is_env {
            &mut self.env_rows
        } else {
            &mut self.header_rows
        }
    }

    pub(super) fn remove_kv_row(
        &mut self,
        is_env: bool,
        row_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.kv_rows_mut(is_env).retain(|r| r.id != row_id);
        if !is_env {
            self.sync_header_rows(window, cx);
        }
        cx.notify();
    }

    pub(super) fn replace_kv_secret(
        &mut self,
        is_env: bool,
        row_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.kv_rows_mut(is_env).iter_mut().find(|r| r.id == row_id) {
            row.saved_mask = None;
            row.saved_key = None;
            row.kept_placeholder = None;
            row.val_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        if !is_env {
            self.sync_header_rows(window, cx);
        }
        cx.notify();
    }

    fn sync_header_rows(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_masked_header_rows() {
            let map = collect_kv_map(&self.header_rows, cx);
            let pretty = if map.is_empty() {
                String::new()
            } else {
                serde_json::to_string_pretty(&map).unwrap_or_default()
            };
            self.headers_json_input
                .update(cx, |s, cx| s.set_value(pretty, window, cx));
        }
    }
}

pub(super) fn format_mcp_json_error(raw: &str, core_msg: &str, cx: &gpui_kit::App) -> String {
    let s = crate::ui::tr(cx).settings();
    if let Err(syntax_err) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        return s.mcp_err_json_invalid(syntax_err.to_string());
    }
    if core_msg.contains("contains no servers")
        || core_msg.contains("must be a JSON object")
        || core_msg.contains("mcpServers must be a JSON object")
    {
        return s.mcp_err_json_empty().to_owned();
    }
    core_msg.to_owned()
}

pub(super) fn collect_kv_map(rows: &[KvInputRow], cx: &gpui_kit::App) -> BTreeMap<String, String> {
    rows.iter()
        .filter_map(|row| {
            let k = if row.kept_placeholder.is_some() {
                row.saved_key
                    .clone()
                    .unwrap_or_else(|| row.key_input.read(cx).value().trim().to_owned())
            } else {
                row.key_input.read(cx).value().trim().to_owned()
            };
            (!k.is_empty()).then(|| {
                let v = row
                    .kept_placeholder
                    .clone()
                    .unwrap_or_else(|| row.val_input.read(cx).value().trim().to_owned());
                (k, v)
            })
        })
        .collect()
}
