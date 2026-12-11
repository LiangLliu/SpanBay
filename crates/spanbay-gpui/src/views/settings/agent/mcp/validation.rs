//! MCP draft validation and transport assembly.

use std::collections::BTreeMap;

use spanbay_desktop::core::model::agent::AgentMcpServer;
use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
use spanbay_desktop::state::{
    McpPageRoute, McpTransportKind, is_valid_remote_url, parse_timeout_seconds, split_command_line,
};

use super::McpSettingsView;
use super::form_state::collect_kv_map;

impl McpSettingsView {
    /// Live form validation matching `mcp-redesign.js::validateForm` (disables Save and surfaces
    /// timeout-range or malformed headers JSON errors immediately).
    pub(super) fn live_form_validation(&self, cx: &gpui_kit::App) -> (bool, Option<String>) {
        let s = crate::ui::tr(cx).settings();
        if self.name_input.read(cx).value().trim().is_empty() {
            return (false, None);
        }
        if parse_timeout_seconds(self.timeout_input.read(cx).value().as_str()).is_err() {
            return (false, Some(s.mcp_err_timeout().to_owned()));
        }
        match self.transport {
            McpTransportKind::Stdio => (
                split_command_line(self.command_input.read(cx).value().as_str())
                    .first()
                    .is_some_and(|cmd| !cmd.is_empty()),
                None,
            ),
            McpTransportKind::Http | McpTransportKind::Sse => {
                if !is_valid_remote_url(self.url_input.read(cx).value().as_str()) {
                    return (false, None);
                }
                if self.headers_open
                    && !self.has_masked_header_rows()
                    && parse_headers_json(self.headers_json_input.read(cx).value().as_str())
                        .is_err()
                {
                    return (false, Some(s.mcp_err_headers_json().to_owned()));
                }
                (true, None)
            }
        }
    }

    pub(super) fn build_server_from_form(
        &self,
        cx: &gpui_kit::App,
    ) -> Result<(AgentMcpServer, Option<u32>), BTreeMap<&'static str, String>> {
        let s = crate::ui::tr(cx).settings();
        let mut errors = BTreeMap::new();

        let name = self.name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            errors.insert("name", s.mcp_err_name().to_owned());
        }
        let timeout_s = match parse_timeout_seconds(self.timeout_input.read(cx).value().as_str()) {
            Ok(v) => v,
            Err(_) => {
                errors.insert("timeout", s.mcp_err_timeout().to_owned());
                None
            }
        };

        let existing = match &self.route {
            McpPageRoute::Detail(id) => self
                .servers
                .iter()
                .find(|v| v.server.id == *id)
                .map(|v| &v.server),
            _ => None,
        };

        let transport = match self.transport {
            McpTransportKind::Stdio => {
                let raw_cmd = self.command_input.read(cx).value().to_string();
                let mut cmd_parts = split_command_line(&raw_cmd);
                let mut args = split_command_line(self.args_input.read(cx).value().as_str());
                let command = if cmd_parts.is_empty() {
                    String::new()
                } else {
                    let head = cmd_parts.remove(0);
                    if !cmd_parts.is_empty() {
                        cmd_parts.append(&mut args);
                        args = cmd_parts;
                    }
                    head
                };
                if command.is_empty() {
                    errors.insert("command", s.mcp_err_command().to_owned());
                }
                let env = collect_kv_map(&self.env_rows, cx);
                let env_allow = match existing.map(|e| &e.transport) {
                    Some(McpTransportConfig::Stdio { env_allow, .. }) => env_allow.clone(),
                    _ => Vec::new(),
                };
                McpTransportConfig::Stdio {
                    command,
                    args,
                    env,
                    env_allow,
                    cwd: self.preserved_cwd.clone().filter(|c| !c.trim().is_empty()),
                }
            }
            McpTransportKind::Http | McpTransportKind::Sse => {
                let url = self.url_input.read(cx).value().trim().to_owned();
                if !is_valid_remote_url(&url) {
                    errors.insert("url", s.mcp_err_url().to_owned());
                }
                let raw_hdrs = self.headers_json_input.read(cx).value().to_string();
                let should_parse_headers_json = match &self.route {
                    McpPageRoute::New => {
                        self.headers_open
                            || raw_hdrs.trim() != super::form_state::DEFAULT_HEADERS_JSON.trim()
                    }
                    _ => true,
                };
                let headers = if self.has_masked_header_rows() {
                    collect_kv_map(&self.header_rows, cx)
                } else if !should_parse_headers_json {
                    BTreeMap::new()
                } else {
                    match parse_headers_json(&raw_hdrs) {
                        Ok(map) => map,
                        Err(()) => {
                            errors.insert("headers", s.mcp_err_headers_json().to_owned());
                            BTreeMap::new()
                        }
                    }
                };
                if self.transport == McpTransportKind::Sse {
                    McpTransportConfig::Sse { url, headers }
                } else {
                    McpTransportConfig::Http { url, headers }
                }
            }
        };

        if !errors.is_empty() {
            return Err(errors);
        }

        let server = AgentMcpServer {
            id: existing.map(|e| e.id.clone()).unwrap_or_default(),
            name,
            transport,
            enabled: existing.is_none_or(|e| e.enabled),
            trusted: existing.is_some_and(|e| e.trusted),
            updated_at_ms: 0,
        };
        Ok((server, timeout_s))
    }
}
fn parse_headers_json(raw: &str) -> Result<BTreeMap<String, String>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(BTreeMap::new());
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).map_err(|_| ())?;
    let mut out = BTreeMap::new();
    for (k, v) in val.as_object().ok_or(())? {
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let val_str = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            _ => return Err(()),
        };
        out.insert(key.to_owned(), val_str);
    }
    Ok(out)
}
