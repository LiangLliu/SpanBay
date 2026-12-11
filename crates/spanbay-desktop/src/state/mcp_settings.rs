//! Headless ViewModel, command-line splitter, and live-status reducer for
//! Settings › Agent › MCP Servers.
//!
//! Pure-Rust logic with zero UI toolkit dependencies, delegating transport JSON
//! parsing/export, secret masking, and timeout bounds to `spanbay_core::agent::mcp`.

use std::collections::BTreeMap;

use spanbay_core::error::AppError;
use spanbay_core::model::agent::AgentMcpServer;
use spanbay_core::{
    agent::mcp::{AgentMcpServerView, McpStatusEvent},
    model::agent::mcp::{
        MCP_CALL_TIMEOUT_DEFAULT_S, MCP_CALL_TIMEOUT_MAX_S, MCP_CALL_TIMEOUT_MIN_S, McpJsonImport,
        McpTransportConfig, ParsedMcpServer, export_mcp_servers_json, mask_secret_last4,
        mcp_name_key, parse_mcp_servers_json,
    },
};

/// Active sub-view inside Settings › Agent › MCP Servers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum McpPageRoute {
    #[default]
    List,
    New,
    Detail(String),
}

/// Active configuration editor tab on the New / Detail pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpEditMode {
    #[default]
    Form,
    Json,
}

/// Transport type selector shown in the Form editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpTransportKind {
    #[default]
    Stdio,
    Http,
    Sse,
}

impl McpTransportKind {
    #[must_use]
    pub const fn from_config(transport: &McpTransportConfig) -> Self {
        match transport {
            McpTransportConfig::Stdio { .. } => Self::Stdio,
            McpTransportConfig::Http { .. } => Self::Http,
            McpTransportConfig::Sse { .. } => Self::Sse,
        }
    }

    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }
}

/// Exact launch audit details shown in the centered stdio confirmation modal.
/// Never displays secret values — only exact argv, working directory, and env key names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStdioConfirmInfo {
    pub server_name: String,
    pub argv_display: String,
    pub cwd_display: Option<String>,
    pub env_keys: Vec<String>,
}

/// Centered modal dialogs owned by `McpSettingsView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpModal {
    StdioConfirm(McpStdioConfirmInfo),
    DeleteConfirm {
        server_id: String,
        server_name: String,
    },
}

/// Validation failure for form fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpValidationError {
    EmptyName,
    EmptyCommand,
    InvalidUrl,
    InvalidCwd,
    TimeoutOutOfRange,
}

/// Transport secret slot kind for Detail JSON masked-secret round-trips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpSecretSlotKind {
    Env,
    Header,
}

/// Frozen mapping for one masked secret rendered in the Detail JSON editor.
///
/// Restored back to `canonical_ref` only when saving the exact same `server_id`,
/// transport `slot_kind`, `key`, and unchanged `display_mask`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpJsonSecretMask {
    pub server_id: String,
    pub slot_kind: McpSecretSlotKind,
    pub key: String,
    pub display_mask: String,
    pub canonical_ref: String,
}

/// Returns `true` when `value` is a stored `{{secret:...}}` placeholder.
#[must_use]
pub fn is_secret_placeholder(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.starts_with("{{secret:") && trimmed.ends_with("}}")
}

/// Shell-like tokenizer for splitting pasted command lines (e.g.
/// `npx -y @modelcontextprotocol/server-filesystem "/my path/docs"`) into `[cmd, arg1, ...]`.
#[must_use]
pub fn split_command_line(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut has_token = false;

    for ch in input.trim().chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            has_token = true;
            continue;
        }
        match ch {
            '\\' if !in_single => {
                escaped = true;
                has_token = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            other => {
                cur.push(other);
                has_token = true;
            }
        }
    }
    if escaped {
        cur.push('\\');
    }
    if has_token {
        out.push(cur);
    }
    out
}

fn quote_shell_token(token: &str) -> String {
    if token.is_empty()
        || token
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
    {
        let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        token.to_owned()
    }
}

/// Formats a single executable command for the Form input, quoting paths with spaces so
/// re-parsing does not split the binary path.
#[must_use]
pub fn format_command_display(command: &str) -> String {
    quote_shell_token(command)
}

/// Formats arguments back into a single space-separated string, quoting any argument that
/// contains whitespace or quotes so re-splitting round-trips losslessly.
#[must_use]
pub fn join_args_display(args: &[String]) -> String {
    args.iter()
        .map(|arg| quote_shell_token(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// If the user pasted a multi-token command line into the `Command` input (e.g.
/// `npx -y @modelcontextprotocol/server-filesystem /path`), returns `Some((command, args_str))`.
/// Single-token inputs (like `npx`, `/usr/local/bin/my-mcp`, or `"/Applications/My App/srv"`)
/// return `None`.
#[must_use]
pub fn try_auto_split_command(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if !trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let parts = split_command_line(trimmed);
    if parts.len() <= 1 {
        return None;
    }
    let cmd = quote_shell_token(parts.first()?);
    let args = join_args_display(&parts[1..]);
    Some((cmd, args))
}

/// Validates and parses the optional timeout input (`5..=3600` seconds; blank = default `120`).
///
/// # Errors
/// Returns [`McpValidationError::TimeoutOutOfRange`] when non-blank and outside `5..=3600`.
pub fn parse_timeout_seconds(raw: &str) -> Result<Option<u32>, McpValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<u32>() {
        Ok(secs) if (MCP_CALL_TIMEOUT_MIN_S..=MCP_CALL_TIMEOUT_MAX_S).contains(&secs) => {
            Ok(Some(secs))
        }
        _ => Err(McpValidationError::TimeoutOutOfRange),
    }
}

/// Validates an HTTP or SSE MCP endpoint URL (allows `{{global.KEY}}` templates).
#[must_use]
pub fn is_valid_remote_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains("{{global.") && trimmed.contains("}}") {
        return true;
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    rest.is_some_and(|after| {
        let host = after.split('/').next().unwrap_or("");
        !host.is_empty() && !after.chars().any(char::is_whitespace)
    })
}

/// Validates an optional working directory (blank is valid; otherwise must be absolute).
#[must_use]
pub fn is_valid_optional_cwd(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || std::path::Path::new(trimmed).is_absolute()
}

/// Parses an interactive MCP JSON editor payload using core's [`parse_mcp_servers_json`].
///
/// Never grants trust from JSON (`trusted` is always restored from `existing`, or `false` for new
/// entries). When `enable_single_stdio_default` is `true` (New › JSON), only a single new `stdio`
/// server takes the enable+confirm path (defaulting to `enabled = true` unless explicitly set to
/// `false`); single new HTTP/SSE and all multi-entry new imports are always saved disabled.
///
/// # Errors
/// Propagates validation errors from [`parse_mcp_servers_json`].
pub fn parse_mcp_editor_json(
    raw: &str,
    existing: &[AgentMcpServer],
    enable_single_stdio_default: bool,
) -> Result<McpJsonImport, AppError> {
    let mut parsed = parse_mcp_servers_json(raw, existing)?;
    for entry in &mut parsed.entries {
        entry.server.trusted = existing
            .iter()
            .find(|old| !entry.server.id.is_empty() && old.id == entry.server.id)
            .is_some_and(|old| old.trusted);
    }
    if enable_single_stdio_default {
        let is_single_new_stdio = parsed.entries.len() == 1
            && parsed.entries.first().is_some_and(|e| {
                e.server.id.is_empty()
                    && matches!(e.server.transport, McpTransportConfig::Stdio { .. })
            });
        if is_single_new_stdio {
            if let Some(only) = parsed.entries.first_mut()
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(raw.trim())
                && let Some(root_obj) = root.as_object()
            {
                let servers_obj = root_obj
                    .get("mcpServers")
                    .and_then(serde_json::Value::as_object)
                    .unwrap_or(root_obj);
                let explicit_enabled = servers_obj
                    .iter()
                    .find(|(k, _)| mcp_name_key(k.trim()) == mcp_name_key(&only.server.name))
                    .and_then(|(_, v)| v.as_object())
                    .and_then(|obj| obj.get("enabled"))
                    .and_then(serde_json::Value::as_bool);
                if explicit_enabled.is_none() {
                    only.server.enabled = true;
                }
            }
        } else {
            for entry in &mut parsed.entries {
                if entry.server.id.is_empty() {
                    entry.server.enabled = false;
                }
            }
        }
    }
    Ok(parsed)
}

/// Exports servers as pretty redacted `{"mcpServers": {...}}` JSON via core.
#[must_use]
pub fn export_redacted_mcp_json(
    servers: &[AgentMcpServer],
    timeouts: &BTreeMap<String, u32>,
) -> String {
    export_mcp_servers_json(servers, Some(timeouts))
}

/// Exports a single server for the Detail JSON editor, replacing canonical `{{secret:...}}` slot
/// refs with literal last-four masks (`"••••abcd"` or `"••••"`) and returning the frozen mapping
/// used to restore unchanged slots on save.
#[must_use]
pub fn export_detail_editor_json(
    sv: &AgentMcpServerView,
    timeouts: &BTreeMap<String, u32>,
) -> (String, Vec<McpJsonSecretMask>) {
    let base = export_redacted_mcp_json(std::slice::from_ref(&sv.server), timeouts);
    let Ok(mut root) = serde_json::from_str::<serde_json::Value>(&base) else {
        return (base, Vec::new());
    };
    let (slot_kind, field_name, ref_kind, raw_slots) = match &sv.server.transport {
        McpTransportConfig::Stdio { env, .. } => (McpSecretSlotKind::Env, "env", "env", env),
        McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. } => {
            (McpSecretSlotKind::Header, "headers", "header", headers)
        }
    };
    let mut masks = Vec::new();
    if let Some(slot_obj) = root
        .get_mut("mcpServers")
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|m| m.get_mut(&sv.server.name))
        .and_then(serde_json::Value::as_object_mut)
        .and_then(|obj| obj.get_mut(field_name))
        .and_then(serde_json::Value::as_object_mut)
    {
        for (key, val) in slot_obj.iter_mut() {
            let canonical = format!("{{{{secret:mcp.{}.{ref_kind}.{key}}}}}", sv.server.id);
            if val.as_str() == Some(canonical.as_str()) {
                let display_mask = sv
                    .secret_hints
                    .get(key)
                    .map(|h| mask_secret_last4(&h.hint))
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "••••".to_owned());
                *val = serde_json::Value::String(display_mask.clone());
                if raw_slots.get(key) == Some(&canonical) {
                    masks.push(McpJsonSecretMask {
                        server_id: sv.server.id.clone(),
                        slot_kind,
                        key: key.clone(),
                        display_mask,
                        canonical_ref: canonical,
                    });
                }
            }
        }
    }
    let pretty = serde_json::to_string_pretty(&root).unwrap_or(base);
    (pretty, masks)
}

/// Parses Detail-page JSON strictly bound to `open`: requires exactly one entry, assigns
/// `open.id`, forbids trust gain, rejects conflicts against other servers, preserves `open.enabled`
/// / `env_allow` when omitted, and restores masked secrets only on exact `(server_id, slot_kind,
/// key, display_mask)` match.
///
/// # Errors
/// Returns validation or conflict errors when the JSON is invalid, contains != 1 server, or
/// collides with another installed server's normalized name.
pub fn parse_mcp_detail_json(
    raw: &str,
    open: &AgentMcpServer,
    all_existing: &[AgentMcpServer],
    secret_masks: &[McpJsonSecretMask],
) -> Result<ParsedMcpServer, AppError> {
    let mut parsed = parse_mcp_servers_json(raw, &[])?;
    if parsed.entries.len() != 1 {
        return Err(AppError::validation(
            "Detail JSON must contain exactly one MCP server",
        ));
    }
    let mut entry = parsed.entries.remove(0);
    entry.server.id = open.id.clone();
    entry.server.trusted = open.trusted;

    if let Ok(root) = serde_json::from_str::<serde_json::Value>(raw.trim())
        && let Some(root_obj) = root.as_object()
    {
        let servers_obj = root_obj
            .get("mcpServers")
            .and_then(serde_json::Value::as_object)
            .unwrap_or(root_obj);
        if let Some((_, val)) = servers_obj.iter().next()
            && let Some(obj) = val.as_object()
        {
            if obj
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .is_none()
            {
                entry.server.enabled = open.enabled;
            }
            if obj.get("env_allow").filter(|v| !v.is_null()).is_none()
                && let (
                    McpTransportConfig::Stdio { env_allow, .. },
                    McpTransportConfig::Stdio {
                        env_allow: old_allow,
                        ..
                    },
                ) = (&mut entry.server.transport, &open.transport)
            {
                *env_allow = old_allow.clone();
            }
        }
    }

    let new_key = mcp_name_key(&entry.server.name);
    if all_existing
        .iter()
        .any(|other| other.id != open.id && mcp_name_key(&other.name) == new_key)
    {
        return Err(AppError::conflict(format!(
            "an MCP server named {} already exists",
            entry.server.name
        )));
    }

    restore_detail_json_secrets(&entry.server.id, &mut entry.server.transport, secret_masks);
    Ok(entry)
}

fn restore_detail_json_secrets(
    server_id: &str,
    transport: &mut McpTransportConfig,
    secret_masks: &[McpJsonSecretMask],
) {
    let (slot_kind, values) = match transport {
        McpTransportConfig::Stdio { env, .. } => (McpSecretSlotKind::Env, env),
        McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. } => {
            (McpSecretSlotKind::Header, headers)
        }
    };
    for (key, value) in values.iter_mut() {
        if let Some(mask) = secret_masks.iter().find(|m| {
            m.server_id == server_id
                && m.slot_kind == slot_kind
                && m.key == *key
                && m.display_mask == *value
        }) {
            *value = mask.canonical_ref.clone();
        }
    }
}

/// Builds the exact stdio launch audit summary shown in the centered confirmation modal.
#[must_use]
pub fn stdio_confirm_info(server: &AgentMcpServer) -> Option<McpStdioConfirmInfo> {
    let McpTransportConfig::Stdio {
        command,
        args,
        env,
        env_allow,
        cwd,
    } = &server.transport
    else {
        return None;
    };
    let cmd_display = quote_shell_token(command);
    let argv_display = if args.is_empty() {
        cmd_display
    } else {
        format!("{cmd_display} {}", join_args_display(args))
    };
    let mut env_keys: Vec<String> = env.keys().cloned().collect();
    for passthrough in env_allow {
        if !env_keys.contains(passthrough) {
            env_keys.push(passthrough.clone());
        }
    }
    Some(McpStdioConfirmInfo {
        server_name: server.name.clone(),
        argv_display,
        cwd_display: cwd.clone().filter(|s| !s.trim().is_empty()),
        env_keys,
    })
}

/// Short single-line transport summary displayed in the MCP server list row.
#[must_use]
pub fn transport_summary(transport: &McpTransportConfig) -> String {
    match transport {
        McpTransportConfig::Stdio { command, args, .. } => {
            let cmd_display = quote_shell_token(command);
            if args.is_empty() {
                cmd_display
            } else {
                format!("{cmd_display} {}", join_args_display(args))
            }
        }
        McpTransportConfig::Http { url, .. } => url.clone(),
        McpTransportConfig::Sse { url, .. } => format!("SSE · {url}"),
    }
}

/// Filters MCP servers by case-insensitive substring match against name, command/args, or URL.
#[must_use]
pub fn filter_mcp_servers<'a>(
    servers: &'a [AgentMcpServerView],
    query: &str,
) -> Vec<&'a AgentMcpServerView> {
    use super::palette::{contains_ascii_case_insensitive, contains_case_insensitive};
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return servers.iter().collect();
    }
    let needle_lower = (!trimmed.is_ascii()).then(|| trimmed.to_lowercase());
    let needle = needle_lower.as_deref().unwrap_or(trimmed);
    servers
        .iter()
        .filter(|sv| {
            if contains_case_insensitive(&sv.server.name, needle) {
                return true;
            }
            match &sv.server.transport {
                McpTransportConfig::Stdio { command, args, .. } => {
                    contains_case_insensitive(command, needle)
                        || args.iter().any(|a| contains_case_insensitive(a, needle))
                }
                McpTransportConfig::Http { url, .. } => {
                    contains_case_insensitive(url, needle)
                        || contains_ascii_case_insensitive("http", trimmed)
                }
                McpTransportConfig::Sse { url, .. } => {
                    contains_case_insensitive(url, needle)
                        || contains_ascii_case_insensitive("sse", trimmed)
                }
            }
        })
        .collect()
}

/// Applies a live [`McpStatusEvent`] from the core status stream onto the in-memory list.
/// Returns `true` if a server row was updated.
pub fn apply_mcp_status_event(servers: &mut [AgentMcpServerView], event: &McpStatusEvent) -> bool {
    let Some(row) = servers.iter_mut().find(|s| s.server.id == event.server_id) else {
        return false;
    };
    let changed = row.status != event.status
        || row.tool_count != event.tool_count
        || row.read_only_count != event.read_only_count;
    row.status = event.status.clone();
    row.tool_count = event.tool_count;
    row.read_only_count = event.read_only_count;
    changed
}

/// Default MCP call timeout re-exported for ViewModel consumers.
pub const DEFAULT_MCP_TIMEOUT_S: u32 = MCP_CALL_TIMEOUT_DEFAULT_S;

#[cfg(test)]
mod tests {
    use spanbay_core::agent::mcp::McpServerStatus;

    use super::*;

    #[test]
    fn command_line_auto_splits_quoted_and_flag_arguments() {
        assert_eq!(try_auto_split_command("npx"), None);
        assert_eq!(try_auto_split_command("/usr/local/bin/mcp-fs"), None);
        assert_eq!(
            try_auto_split_command("\"/Applications/My App/bin/srv\""),
            None
        );

        let (cmd, args) = try_auto_split_command(
            "npx -y @modelcontextprotocol/server-filesystem \"/Users/dev/My Docs\"",
        )
        .expect("should split multi-token command");
        assert_eq!(cmd, "npx");
        assert_eq!(
            split_command_line(&args),
            vec![
                "-y",
                "@modelcontextprotocol/server-filesystem",
                "/Users/dev/My Docs"
            ]
        );

        let (quoted_cmd, quoted_args) =
            try_auto_split_command("\"/Applications/My App/bin/srv\" --dir \"/Users/dev/My Docs\"")
                .expect("should split quoted executable with args");
        assert_eq!(quoted_cmd, "\"/Applications/My App/bin/srv\"");
        assert_eq!(
            split_command_line(&quoted_cmd),
            vec!["/Applications/My App/bin/srv"]
        );
        assert_eq!(
            split_command_line(&quoted_args),
            vec!["--dir", "/Users/dev/My Docs"]
        );
        assert_eq!(
            format_command_display("/Applications/My App/bin/srv"),
            "\"/Applications/My App/bin/srv\""
        );
    }

    #[test]
    fn parse_editor_json_enables_only_single_new_stdio_and_never_grants_trust() {
        // Single new stdio defaults enabled = true; explicit false honored.
        let single_stdio = r#"{"mem":{"type":"stdio","command":"npx","args":["-y","srv"]}}"#;
        let parsed = parse_mcp_editor_json(single_stdio, &[], true).expect("valid stdio");
        assert_eq!(parsed.entries.len(), 1);
        assert!(parsed.entries[0].server.enabled);
        assert!(!parsed.entries[0].server.trusted);

        let single_stdio_off = r#"{"mem":{"type":"stdio","command":"npx","enabled":false}}"#;
        let parsed_off = parse_mcp_editor_json(single_stdio_off, &[], true).expect("valid");
        assert!(!parsed_off.entries[0].server.enabled);

        // Single new HTTP and SSE are saved disabled, even if `"enabled": true` is pasted.
        let single_http =
            r#"{"ctx":{"type":"http","url":"https://mcp.example.com/mcp","enabled":true}}"#;
        let parsed_http = parse_mcp_editor_json(single_http, &[], true).expect("valid http");
        assert!(!parsed_http.entries[0].server.enabled);

        let single_sse =
            r#"{"old":{"type":"sse","url":"https://mcp.example.com/sse","enabled":true}}"#;
        let parsed_sse = parse_mcp_editor_json(single_sse, &[], true).expect("valid sse");
        assert!(!parsed_sse.entries[0].server.enabled);
        assert!(matches!(
            parsed_sse.entries[0].server.transport,
            McpTransportConfig::Sse { .. }
        ));

        // Multi-server new imports are saved disabled, even with `"enabled": true`.
        let multi = r#"{
            "mcpServers": {
                "linear": { "type": "http", "url": "https://mcp.linear.app/mcp", "enabled": true },
                "local": { "type": "stdio", "command": "npx", "args": ["-y", "srv"], "enabled": true }
            }
        }"#;
        let parsed_multi = parse_mcp_editor_json(multi, &[], true).expect("valid multi");
        assert_eq!(parsed_multi.entries.len(), 2);
        assert!(parsed_multi.entries.iter().all(|e| !e.server.enabled));

        // Pasted `"trusted": true` on an existing untrusted server never grants trust.
        let existing = vec![AgentMcpServer {
            id: "mcp_1".to_owned(),
            name: "local".to_owned(),
            transport: McpTransportConfig::Stdio {
                command: "npx".to_owned(),
                args: vec![],
                env: BTreeMap::new(),
                env_allow: vec![],
                cwd: None,
            },
            enabled: true,
            trusted: false,
            updated_at_ms: 0,
        }];
        let trust_attempt = r#"{"local":{"type":"stdio","command":"npx","trusted":true}}"#;
        let parsed_trust = parse_mcp_editor_json(trust_attempt, &existing, true).expect("valid");
        assert!(!parsed_trust.entries[0].server.trusted);
    }

    #[test]
    fn detail_json_binds_open_server_and_restores_exact_secret_masks_only() {
        use spanbay_core::secrets::SecretHint;

        let mut env = BTreeMap::new();
        env.insert(
            "API_KEY".to_owned(),
            "{{secret:mcp.mcp_a.env.API_KEY}}".to_owned(),
        );
        env.insert("NODE_ENV".to_owned(), "production".to_owned());
        let mut hints = BTreeMap::new();
        hints.insert(
            "API_KEY".to_owned(),
            SecretHint {
                secret_ref: "mcp.mcp_a.env.API_KEY".to_owned(),
                has_secret: true,
                hint: "sk-…4b9e".to_owned(),
                updated_at_ms: 1,
            },
        );
        let srv_a = AgentMcpServer {
            id: "mcp_a".to_owned(),
            name: "alpha".to_owned(),
            transport: McpTransportConfig::Stdio {
                command: "npx".to_owned(),
                args: vec!["-y".to_owned(), "srv".to_owned()],
                env,
                env_allow: vec!["HOME".to_owned()],
                cwd: None,
            },
            enabled: true,
            trusted: false,
            updated_at_ms: 0,
        };
        let srv_b = AgentMcpServer {
            id: "mcp_b".to_owned(),
            name: "beta".to_owned(),
            transport: McpTransportConfig::Http {
                url: "https://beta.example.com/mcp".to_owned(),
                headers: BTreeMap::new(),
            },
            enabled: true,
            trusted: true,
            updated_at_ms: 0,
        };
        let view_a = AgentMcpServerView {
            server: srv_a.clone(),
            status: McpServerStatus::Running,
            tool_count: None,
            read_only_count: None,
            trust_state: None,
            drifted_tools: None,
            needs_restart: false,
            secret_hints: hints,
        };

        let (json_text, masks) = export_detail_editor_json(&view_a, &BTreeMap::new());
        assert!(!json_text.contains("{{secret:"));
        assert!(json_text.contains("••••4b9e"));
        assert_eq!(masks.len(), 1);

        // Unchanged mask restores canonical ref; `"trusted": true` still ignored.
        let edited = json_text
            .replace("\"srv\"", "\"srv-v2\"")
            .replace("\"trusted\": false", "\"trusted\": true");
        let parsed =
            parse_mcp_detail_json(&edited, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid detail edit");
        assert_eq!(parsed.server.id, "mcp_a");
        assert!(!parsed.server.trusted);
        assert!(matches!(
            &parsed.server.transport,
            McpTransportConfig::Stdio { env, .. }
                if env.get("API_KEY").map(String::as_str) == Some("{{secret:mcp.mcp_a.env.API_KEY}}")
        ));

        // Replacing the mask value saves the new value literally (not restored).
        let replaced = json_text.replace("••••4b9e", "new-token-9999");
        let parsed_rep =
            parse_mcp_detail_json(&replaced, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid replacement");
        assert!(matches!(
            &parsed_rep.server.transport,
            McpTransportConfig::Stdio { env, .. }
                if env.get("API_KEY").map(String::as_str) == Some("new-token-9999")
        ));

        // Switching transport slot (stdio env -> http header) never restores env mask.
        let cross_slot = r#"{"alpha":{"type":"http","url":"https://a.example.com/mcp","headers":{"API_KEY":"••••4b9e"}}}"#;
        let parsed_slot =
            parse_mcp_detail_json(cross_slot, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid http");
        assert!(matches!(
            &parsed_slot.server.transport,
            McpTransportConfig::Http { headers, .. }
                if headers.get("API_KEY").map(String::as_str) == Some("••••4b9e")
        ));

        // Another server id never restores server A's mask.
        let cross_srv = r#"{"beta":{"type":"stdio","command":"npx","env":{"API_KEY":"••••4b9e"}}}"#;
        let parsed_b =
            parse_mcp_detail_json(cross_srv, &srv_b, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid b");
        assert!(matches!(
            &parsed_b.server.transport,
            McpTransportConfig::Stdio { env, .. }
                if env.get("API_KEY").map(String::as_str) == Some("••••4b9e")
        ));

        // Different env key on the same server never reuses API_KEY's mask.
        let cross_key =
            r#"{"alpha":{"type":"stdio","command":"npx","env":{"OTHER_KEY":"••••4b9e"}}}"#;
        let parsed_key =
            parse_mcp_detail_json(cross_key, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid cross key");
        assert!(matches!(
            &parsed_key.server.transport,
            McpTransportConfig::Stdio { env, .. }
                if env.get("OTHER_KEY").map(String::as_str) == Some("••••4b9e")
        ));

        // Header secret mask round-trips for HTTP/SSE and is not reused across slots.
        let mut hdrs_b = BTreeMap::new();
        hdrs_b.insert(
            "Authorization".to_owned(),
            "{{secret:mcp.mcp_b.header.Authorization}}".to_owned(),
        );
        let mut hints_b = BTreeMap::new();
        hints_b.insert(
            "Authorization".to_owned(),
            SecretHint {
                secret_ref: "mcp.mcp_b.header.Authorization".to_owned(),
                has_secret: true,
                hint: "Be…9f2a".to_owned(),
                updated_at_ms: 1,
            },
        );
        let mut srv_b_hdr = srv_b.clone();
        srv_b_hdr.transport = McpTransportConfig::Http {
            url: "https://beta.example.com/mcp".to_owned(),
            headers: hdrs_b,
        };
        let view_b = AgentMcpServerView {
            server: srv_b_hdr.clone(),
            status: McpServerStatus::Running,
            tool_count: None,
            read_only_count: None,
            trust_state: None,
            drifted_tools: None,
            needs_restart: false,
            secret_hints: hints_b,
        };
        let (json_b, masks_b) = export_detail_editor_json(&view_b, &BTreeMap::new());
        assert!(!json_b.contains("{{secret:"));
        assert!(json_b.contains("••••9f2a"));
        let parsed_b_keep = parse_mcp_detail_json(
            &json_b,
            &srv_b_hdr,
            &[srv_a.clone(), srv_b_hdr.clone()],
            &masks_b,
        )
        .expect("keep header secret");
        assert!(matches!(
            &parsed_b_keep.server.transport,
            McpTransportConfig::Http { headers, .. }
                if headers.get("Authorization").map(String::as_str)
                    == Some("{{secret:mcp.mcp_b.header.Authorization}}")
        ));
        let hdr_to_env =
            r#"{"beta":{"type":"stdio","command":"npx","env":{"Authorization":"••••9f2a"}}}"#;
        let parsed_b_env = parse_mcp_detail_json(
            hdr_to_env,
            &srv_b_hdr,
            &[srv_a.clone(), srv_b_hdr.clone()],
            &masks_b,
        )
        .expect("header mask not reused as env");
        assert!(matches!(
            &parsed_b_env.server.transport,
            McpTransportConfig::Stdio { env, .. }
                if env.get("Authorization").map(String::as_str) == Some("••••9f2a")
        ));

        // Renaming to another server's name is rejected; multi-entry is rejected.
        let conflict = r#"{"beta":{"type":"stdio","command":"npx"}}"#;
        assert!(
            parse_mcp_detail_json(conflict, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .is_err()
        );
        let multi = r#"{"alpha":{"type":"stdio","command":"npx"},"gamma":{"type":"stdio","command":"uvx"}}"#;
        assert!(
            parse_mcp_detail_json(multi, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks).is_err()
        );

        // Renaming to a fresh name keeps open id, enabled, and env_allow.
        let renamed = r#"{"gamma":{"type":"stdio","command":"npx"}}"#;
        let parsed_ren =
            parse_mcp_detail_json(renamed, &srv_a, &[srv_a.clone(), srv_b.clone()], &masks)
                .expect("valid rename");
        assert_eq!(parsed_ren.server.id, "mcp_a");
        assert_eq!(parsed_ren.server.name, "gamma");
        assert!(parsed_ren.server.enabled);
        assert!(matches!(
            &parsed_ren.server.transport,
            McpTransportConfig::Stdio { env_allow, .. } if *env_allow == ["HOME"]
        ));
    }

    #[test]
    fn status_event_reducer_updates_matching_server_including_idle() {
        let mut list = vec![AgentMcpServerView {
            server: AgentMcpServer {
                id: "mcp_1".to_owned(),
                name: "fs".to_owned(),
                transport: McpTransportConfig::Stdio {
                    command: "npx".to_owned(),
                    args: vec![],
                    env: BTreeMap::new(),
                    env_allow: vec![],
                    cwd: None,
                },
                enabled: true,
                trusted: false,
                updated_at_ms: 0,
            },
            status: McpServerStatus::Idle,
            tool_count: None,
            read_only_count: None,
            trust_state: None,
            drifted_tools: None,
            needs_restart: false,
            secret_hints: BTreeMap::new(),
        }];
        let ev = McpStatusEvent {
            server_id: "mcp_1".to_owned(),
            status: McpServerStatus::Running,
            tool_count: Some(5),
            read_only_count: Some(3),
        };
        assert!(apply_mcp_status_event(&mut list, &ev));
        assert_eq!(list[0].status, McpServerStatus::Running);
        assert_eq!(list[0].tool_count, Some(5));
        assert_eq!(list[0].read_only_count, Some(3));
    }

    #[test]
    fn timeout_bounds_enforce_5_to_3600() {
        assert_eq!(parse_timeout_seconds(""), Ok(None));
        assert_eq!(parse_timeout_seconds("5"), Ok(Some(5)));
        assert_eq!(parse_timeout_seconds("3600"), Ok(Some(3600)));
        assert_eq!(
            parse_timeout_seconds("4"),
            Err(McpValidationError::TimeoutOutOfRange)
        );
        assert_eq!(
            parse_timeout_seconds("3601"),
            Err(McpValidationError::TimeoutOutOfRange)
        );
    }
}
