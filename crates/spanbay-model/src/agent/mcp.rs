//! How to reach an MCP server.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use spanbay_base::error::AppError;
use spanbay_base::secrets::SecretRef;

use super::AgentMcpServer;
use crate::variables::contains_global_ref;

/// Minimum allowed per-server MCP tool-call timeout.
pub const MCP_CALL_TIMEOUT_MIN_S: u32 = 5;
/// Maximum allowed per-server MCP tool-call timeout.
pub const MCP_CALL_TIMEOUT_MAX_S: u32 = 3_600;
/// Default per-server MCP tool-call timeout when not overridden.
pub const MCP_CALL_TIMEOUT_DEFAULT_S: u32 = 120;
/// How to reach an MCP server.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpTransportConfig {
    /// Spawn a child process and talk newline-delimited JSON-RPC over its stdio.
    Stdio {
        /// Executable to run.
        command: String,
        /// Arguments of the executable.
        #[serde(default)]
        args: Vec<String>,
        /// Variables added to the minimal base environment. Stored configs hold `{{secret:…}}`
        /// placeholders here; `spanbay_agent::agent::mcp::credentials::resolve_transport` swaps in the values.
        #[serde(default)]
        env: BTreeMap<String, String>,
        /// Names of parent-process variables passed through besides the base set
        /// (`spanbay_agent::agent::mcp::stdio::BASE_ENV`); the user's explicit choice, so no name is refused.
        #[serde(default)]
        env_allow: Vec<String>,
        /// Working directory (an absolute path). Default: the session's workspace, else
        /// `<data dir>/mcp/<server id>`; never the home directory.
        #[serde(default)]
        cwd: Option<String>,
    },
    /// Talk streamable HTTP to this endpoint.
    Http {
        /// The MCP endpoint (http or https).
        url: String,
        /// Extra headers sent with every request (for example `Authorization`). Stored configs
        /// hold `{{secret:…}}` placeholders as values.
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
    /// Talk legacy HTTP+SSE (MCP 2024-11-05) to this endpoint.
    Sse {
        /// The MCP SSE endpoint (http or https).
        url: String,
        /// Extra headers sent with the SSE stream GET and every POST request (for example
        /// `Authorization`). Stored configs hold `{{secret:…}}` placeholders as values.
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

impl std::fmt::Debug for McpTransportConfig {
    /// Names only: after `resolve_transport` the environment and header values (and arguments)
    /// hold the secrets themselves, and a URL may carry a token, so none of them is printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio {
                command,
                args,
                env,
                env_allow,
                cwd,
            } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", &format_args!("<{} args>", args.len()))
                .field("env", &env.keys().collect::<Vec<_>>())
                .field("env_allow", env_allow)
                .field("cwd", cwd)
                .finish(),
            Self::Http { url, headers } => f
                .debug_struct("Http")
                .field(
                    "origin",
                    &url::Url::parse(url).map_or_else(
                        |_| "<invalid url>".to_owned(),
                        |url| url.origin().ascii_serialization(),
                    ),
                )
                .field("headers", &headers.keys().collect::<Vec<_>>())
                .finish(),
            Self::Sse { url, headers } => f
                .debug_struct("Sse")
                .field(
                    "origin",
                    &url::Url::parse(url).map_or_else(
                        |_| "<invalid url>".to_owned(),
                        |url| url.origin().ascii_serialization(),
                    ),
                )
                .field("headers", &headers.keys().collect::<Vec<_>>())
                .finish(),
        }
    }
}

/// Validates a per-server MCP tool-call timeout (`5..=3600`).
///
/// # Errors
/// [`AppError::Validation`] when `seconds` is outside [`MCP_CALL_TIMEOUT_MIN_S`]..=[`MCP_CALL_TIMEOUT_MAX_S`].
pub fn validate_mcp_call_timeout_s(seconds: u32) -> Result<u32, AppError> {
    if !(MCP_CALL_TIMEOUT_MIN_S..=MCP_CALL_TIMEOUT_MAX_S).contains(&seconds) {
        return Err(AppError::validation(format!(
            "MCP call timeout must be between {MCP_CALL_TIMEOUT_MIN_S} and {MCP_CALL_TIMEOUT_MAX_S} seconds"
        )));
    }
    Ok(seconds)
}

/// What a server name becomes inside a tool function name. Two names with the same key (`my.srv`,
/// `my_srv`) would share one tool-name prefix, so a saved server must have a key of its own.
#[must_use]
pub fn mcp_name_key(server_name: &str) -> String {
    server_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Formats a stored [`spanbay_base::secrets::SecretHint::hint`] string (such as `"sk-…9f2a"`,
/// `"…9f2a"`, or `"••••"`) into a uniform `"••••abcd"` masked display string (or `"••••"` when no
/// trailing characters are revealed, or `""` when empty). Never inspects raw secrets.
#[must_use]
pub fn mask_secret_last4(hint: &str) -> String {
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((_, tail)) = trimmed.rsplit_once('…') {
        let tail = tail.trim();
        if !tail.is_empty() {
            let last4: String = tail
                .chars()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            return format!("••••{last4}");
        }
    }
    "••••".to_owned()
}

/// One server parsed from an imported MCP JSON snippet, with optional per-server timeout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMcpServer {
    /// Parsed server record (`id` matches `existing` when updating, else empty).
    pub server: AgentMcpServer,
    /// Optional per-server call timeout override (`5..=3600`).
    pub timeout_s: Option<u32>,
}

/// Outcome of [`parse_mcp_servers_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpJsonImport {
    /// Parsed servers in JSON object order.
    pub entries: Vec<ParsedMcpServer>,
    /// Servers not present in `existing`.
    pub added: usize,
    /// Servers matched to an entry in `existing`.
    pub updated: usize,
}

fn parse_string_map(
    obj: &Map<String, Value>,
    field: &str,
    server_name: &str,
) -> Result<BTreeMap<String, String>, AppError> {
    let Some(raw) = obj.get(field) else {
        return Ok(BTreeMap::new());
    };
    if raw.is_null() {
        return Ok(BTreeMap::new());
    }
    let Some(map) = raw.as_object() else {
        return Err(AppError::validation(format!(
            "MCP server `{server_name}` field `{field}` must be a JSON object"
        )));
    };
    let mut out = BTreeMap::new();
    for (key, value) in map {
        let Some(text) = value.as_str() else {
            return Err(AppError::validation(format!(
                "MCP server `{server_name}` field `{field}.{key}` must be a string"
            )));
        };
        out.insert(key.clone(), text.to_owned());
    }
    Ok(out)
}

fn parse_string_vec(
    obj: &Map<String, Value>,
    field: &str,
    server_name: &str,
) -> Result<Option<Vec<String>>, AppError> {
    let Some(raw) = obj.get(field) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Some(arr) = raw.as_array() else {
        return Err(AppError::validation(format!(
            "MCP server `{server_name}` field `{field}` must be an array of strings"
        )));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(text) = item.as_str() else {
            return Err(AppError::validation(format!(
                "MCP server `{server_name}` field `{field}` must contain only strings"
            )));
        };
        out.push(text.to_owned());
    }
    Ok(Some(out))
}

fn parse_timeout_field(
    obj: &Map<String, Value>,
    server_name: &str,
) -> Result<Option<u32>, AppError> {
    let raw = obj.get("timeout").or_else(|| obj.get("timeout_s"));
    let Some(raw) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let seconds = raw
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            AppError::validation(format!(
                "MCP server `{server_name}` timeout must be an integer between \
                 {MCP_CALL_TIMEOUT_MIN_S} and {MCP_CALL_TIMEOUT_MAX_S}"
            ))
        })?;
    validate_mcp_call_timeout_s(seconds).map(Some)
}

fn non_empty_str<'a>(obj: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Parses an MCP servers JSON snippet into [`AgentMcpServer`] entries.
///
/// Accepts both `{"mcpServers": {"name": {...}}}` and bare `{"name": {...}}` (single or multiple
/// servers). Supports `"type"` (or `"transport"` / `"kind"`) values `"stdio"`, `"http"`
/// (`"streamable-http"` / `"streamable_http"`), and `"sse"`; when type is omitted, entries with
/// `"url"` default to Streamable HTTP (`Http`) and entries with `"command"` default to `Stdio`.
///
/// Existing servers are matched by [`mcp_name_key`] (preserving `id`, `env_allow`, and unless
/// explicitly overridden in JSON, `enabled` / `trusted`). Brand-new servers always start with
/// `trusted = false` and default to `enabled = false` unless `"enabled": true` is explicitly set.
///
/// # Errors
/// [`AppError::Validation`] for malformed JSON, empty server sets, unsupported transport types,
/// missing `command`/`url`, invalid timeout ranges, or colliding normalized server names.
pub fn parse_mcp_servers_json(
    raw: &str,
    existing: &[AgentMcpServer],
) -> Result<McpJsonImport, AppError> {
    let root: Value = serde_json::from_str(raw.trim())
        .map_err(|err| AppError::validation(format!("Invalid MCP JSON: {err}")))?;
    let Some(root_obj) = root.as_object() else {
        return Err(AppError::validation(
            "MCP JSON must be an object ({\"name\": {...}} or {\"mcpServers\": {\"name\": {...}}})",
        ));
    };
    let servers_obj = match root_obj.get("mcpServers") {
        Some(Value::Object(map)) => map,
        Some(_) => {
            return Err(AppError::validation(
                "Field `mcpServers` must be a JSON object mapping server names to configs",
            ));
        }
        None => root_obj,
    };
    if servers_obj.is_empty() {
        return Err(AppError::validation(
            "MCP JSON configuration contains no servers",
        ));
    }

    let mut entries = Vec::with_capacity(servers_obj.len());
    let mut seen_keys = HashSet::with_capacity(servers_obj.len());
    let mut added = 0usize;
    let mut updated = 0usize;

    for (raw_name, val) in servers_obj {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(AppError::validation("MCP server name must not be empty"));
        }
        let key = mcp_name_key(name);
        if !seen_keys.insert(key.clone()) {
            return Err(AppError::validation(format!(
                "Duplicate MCP server name `{name}` in JSON"
            )));
        }
        let Some(obj) = val.as_object() else {
            return Err(AppError::validation(format!(
                "MCP server `{name}` must be a JSON object"
            )));
        };
        let prev = existing.iter().find(|s| mcp_name_key(&s.name) == key);
        if prev.is_some() {
            updated += 1;
        } else {
            added += 1;
        }
        let existing_id = prev.map(|s| s.id.clone()).unwrap_or_default();

        let explicit_type = obj
            .get("type")
            .or_else(|| obj.get("transport"))
            .or_else(|| obj.get("kind"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let transport = match explicit_type.as_deref() {
            Some("sse") => {
                let url = non_empty_str(obj, "url").ok_or_else(|| {
                    AppError::validation(format!("MCP SSE server `{name}` needs a `url`"))
                })?;
                let headers = parse_string_map(obj, "headers", name)?;
                McpTransportConfig::Sse {
                    url: url.to_owned(),
                    headers,
                }
            }
            Some("http" | "streamable-http" | "streamable_http" | "streamablehttp") => {
                let url = non_empty_str(obj, "url").ok_or_else(|| {
                    AppError::validation(format!("MCP HTTP server `{name}` needs a `url`"))
                })?;
                let headers = parse_string_map(obj, "headers", name)?;
                McpTransportConfig::Http {
                    url: url.to_owned(),
                    headers,
                }
            }
            Some("stdio") => parse_stdio_entry(obj, name, prev)?,
            Some(other) => {
                return Err(AppError::validation(format!(
                    "MCP server `{name}` has unsupported transport type `{other}` \
                     (expected stdio, http, or sse)"
                )));
            }
            None => {
                if let Some(url) = non_empty_str(obj, "url") {
                    let headers = parse_string_map(obj, "headers", name)?;
                    McpTransportConfig::Http {
                        url: url.to_owned(),
                        headers,
                    }
                } else if non_empty_str(obj, "command").is_some() {
                    parse_stdio_entry(obj, name, prev)?
                } else {
                    return Err(AppError::validation(format!(
                        "MCP server `{name}` needs a `command` (stdio) or `url` (http/sse)"
                    )));
                }
            }
        };

        let timeout_s = parse_timeout_field(obj, name)?;
        let (enabled, trusted) = match prev {
            Some(old) => (
                obj.get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(old.enabled),
                obj.get("trusted")
                    .and_then(Value::as_bool)
                    .unwrap_or(old.trusted),
            ),
            None => (
                obj.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                false,
            ),
        };

        entries.push(ParsedMcpServer {
            server: AgentMcpServer {
                id: existing_id,
                name: name.to_owned(),
                transport,
                enabled,
                trusted,
                updated_at_ms: 0,
            },
            timeout_s,
        });
    }

    Ok(McpJsonImport {
        entries,
        added,
        updated,
    })
}

fn parse_stdio_entry(
    obj: &Map<String, Value>,
    name: &str,
    prev: Option<&AgentMcpServer>,
) -> Result<McpTransportConfig, AppError> {
    let command = non_empty_str(obj, "command").ok_or_else(|| {
        AppError::validation(format!("MCP stdio server `{name}` needs a `command`"))
    })?;
    let args = parse_string_vec(obj, "args", name)?.unwrap_or_default();
    let env = parse_string_map(obj, "env", name)?;
    let env_allow = match parse_string_vec(obj, "env_allow", name)? {
        Some(list) => list,
        None => match prev.map(|s| &s.transport) {
            Some(McpTransportConfig::Stdio { env_allow, .. }) => env_allow.clone(),
            _ => Vec::new(),
        },
    };
    let cwd = non_empty_str(obj, "cwd").map(str::to_owned);
    Ok(McpTransportConfig::Stdio {
        command: command.to_owned(),
        args,
        env,
        env_allow,
        cwd,
    })
}

fn safe_export_map(
    values: &BTreeMap<String, String>,
    server_id: &str,
    make_ref: fn(&str, &str) -> SecretRef,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in values {
        let exported = if value.is_empty()
            || (value.starts_with("{{secret:") && value.ends_with("}}"))
            || contains_global_ref(value)
        {
            value.clone()
        } else if !server_id.is_empty() {
            make_ref(server_id, key).placeholder()
        } else {
            String::new()
        };
        out.insert(key.clone(), Value::String(exported));
    }
    out
}

/// Serializes `servers` into pretty-printed `{"mcpServers": { ... }}` JSON with explicit
/// `"type": "stdio" | "http" | "sse"`, never emitting raw secret values.
#[must_use]
pub fn export_mcp_servers_json(
    servers: &[AgentMcpServer],
    timeouts_s: Option<&BTreeMap<String, u32>>,
) -> String {
    let mut map = Map::new();
    for server in servers {
        let mut obj = Map::new();
        match &server.transport {
            McpTransportConfig::Stdio {
                command,
                args,
                env,
                env_allow,
                cwd,
            } => {
                obj.insert("type".to_owned(), Value::String("stdio".to_owned()));
                obj.insert("command".to_owned(), Value::String(command.clone()));
                if !args.is_empty() {
                    obj.insert("args".to_owned(), serde_json::json!(args));
                }
                if !env.is_empty() {
                    obj.insert(
                        "env".to_owned(),
                        Value::Object(safe_export_map(env, &server.id, SecretRef::mcp_env)),
                    );
                }
                if !env_allow.is_empty() {
                    obj.insert("env_allow".to_owned(), serde_json::json!(env_allow));
                }
                if let Some(cwd) = cwd {
                    obj.insert("cwd".to_owned(), Value::String(cwd.clone()));
                }
            }
            McpTransportConfig::Http { url, headers } => {
                obj.insert("type".to_owned(), Value::String("http".to_owned()));
                obj.insert("url".to_owned(), Value::String(url.clone()));
                if !headers.is_empty() {
                    obj.insert(
                        "headers".to_owned(),
                        Value::Object(safe_export_map(headers, &server.id, SecretRef::mcp_header)),
                    );
                }
            }
            McpTransportConfig::Sse { url, headers } => {
                obj.insert("type".to_owned(), Value::String("sse".to_owned()));
                obj.insert("url".to_owned(), Value::String(url.clone()));
                if !headers.is_empty() {
                    obj.insert(
                        "headers".to_owned(),
                        Value::Object(safe_export_map(headers, &server.id, SecretRef::mcp_header)),
                    );
                }
            }
        }
        if let Some(timeout) = timeouts_s
            .and_then(|t| t.get(&server.id).copied())
            .filter(|&s| s != MCP_CALL_TIMEOUT_DEFAULT_S)
        {
            obj.insert("timeout".to_owned(), Value::from(timeout));
        }
        obj.insert("enabled".to_owned(), Value::Bool(server.enabled));
        obj.insert("trusted".to_owned(), Value::Bool(server.trusted));
        map.insert(server.name.clone(), Value::Object(obj));
    }
    serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": map }))
        .unwrap_or_else(|_| "{\n  \"mcpServers\": {}\n}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_export_mcp_servers_json_handles_sse_bare_object_and_url_inference() {
        // Bare {"name": {...}} object with explicit SSE, url-without-type -> Http, and stdio.
        let raw = r#"{
            "legacy-sse": {
                "type": "sse",
                "url": "https://mcp.example.com/sse",
                "headers": { "Authorization": "Bearer secret-123456" },
                "timeout": 45
            },
            "default-http": {
                "url": "https://mcp.example.com/mcp"
            },
            "local-tool": {
                "command": "npx",
                "args": ["-y", "@mcp/server-fs"],
                "env": { "TOKEN": "tok-value" }
            }
        }"#;
        let imported = parse_mcp_servers_json(raw, &[]).expect("parses bare json");
        assert_eq!(imported.added, 3);
        assert_eq!(imported.updated, 0);

        let sse = imported
            .entries
            .iter()
            .find(|e| e.server.name == "legacy-sse")
            .expect("sse entry");
        assert_eq!(sse.timeout_s, Some(45));
        assert!(!sse.server.enabled && !sse.server.trusted);
        assert!(matches!(
            &sse.server.transport,
            McpTransportConfig::Sse { url, headers }
                if url == "https://mcp.example.com/sse"
                    && headers.get("Authorization").map(String::as_str) == Some("Bearer secret-123456")
        ));

        let http = imported
            .entries
            .iter()
            .find(|e| e.server.name == "default-http")
            .expect("http entry");
        assert_eq!(http.timeout_s, None);
        assert!(matches!(
            &http.server.transport,
            McpTransportConfig::Http { url, .. } if url == "https://mcp.example.com/mcp"
        ));

        // Export writes `"type": "sse" | "http" | "stdio"` and never emits raw secret values.
        let stored = vec![AgentMcpServer {
            id: "mcp_sse_1".to_owned(),
            name: "legacy.sse".to_owned(),
            transport: McpTransportConfig::Sse {
                url: "https://mcp.example.com/sse".to_owned(),
                headers: BTreeMap::from([(
                    "Authorization".to_owned(),
                    "Bearer raw-should-not-leak".to_owned(),
                )]),
            },
            enabled: true,
            trusted: true,
            updated_at_ms: 0,
        }];
        let timeouts = BTreeMap::from([("mcp_sse_1".to_owned(), 45)]);
        let exported = export_mcp_servers_json(&stored, Some(&timeouts));
        assert!(!exported.contains("raw-should-not-leak"));
        assert!(exported.contains("\"type\": \"sse\""));
        assert!(exported.contains("{{secret:mcp.mcp_sse_1.header.Authorization}}"));

        // Re-importing wrapped {"mcpServers": ...} matches normalized server name and preserves id.
        let reimported = parse_mcp_servers_json(&exported, &stored).expect("round-trips");
        assert_eq!(reimported.added, 0);
        assert_eq!(reimported.updated, 1);
        assert_eq!(reimported.entries[0].server.id, "mcp_sse_1");
        assert_eq!(reimported.entries[0].timeout_s, Some(45));
        assert!(matches!(
            reimported.entries[0].server.transport,
            McpTransportConfig::Sse { .. }
        ));
    }

    #[test]
    fn parse_mcp_servers_json_rejects_invalid_timeout_and_type() {
        assert!(
            parse_mcp_servers_json(r#"{"a":{"type":"sse","url":"https://x","timeout":4}}"#, &[])
                .is_err()
        );
        assert!(
            parse_mcp_servers_json(
                r#"{"a":{"type":"sse","url":"https://x","timeout":3601}}"#,
                &[]
            )
            .is_err()
        );
        assert!(parse_mcp_servers_json(r#"{"a":{"type":"grpc","url":"https://x"}}"#, &[]).is_err());
        assert!(parse_mcp_servers_json(r#"{"a":{"type":"sse","command":"npx"}}"#, &[]).is_err());
        assert!(validate_mcp_call_timeout_s(MCP_CALL_TIMEOUT_MIN_S).is_ok());
        assert!(validate_mcp_call_timeout_s(MCP_CALL_TIMEOUT_MAX_S).is_ok());
        assert!(validate_mcp_call_timeout_s(4).is_err());
        assert!(validate_mcp_call_timeout_s(3_601).is_err());
    }

    #[test]
    fn mask_secret_last4_formats_stored_hints() {
        assert_eq!(mask_secret_last4("sk-…9f2a"), "••••9f2a");
        assert_eq!(mask_secret_last4("…4b9e"), "••••4b9e");
        assert_eq!(mask_secret_last4("••••"), "••••");
        assert_eq!(mask_secret_last4(""), "");
    }
}
