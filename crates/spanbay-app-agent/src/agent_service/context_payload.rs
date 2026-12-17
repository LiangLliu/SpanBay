//! Objects as context for a message: `@` mentions and "Ask agent".
//!
//! Turn a [`ContextRef`] (workspace file/folder, saved request, history
//! entry, environment, flow, mock server, chat session, gateway log row, probe result, or failed
//! assertion) into one tagged text part (`<context kind="…" label="…">…</context>`) for the model.
//!
//! Trust boundary: the client only names an object ID or a workspace-relative path; core resolves
//! and reads it. File and folder references are always confined to the session's bound
//! `workspace_dir` via [`PathGuard`] (rejecting absolute paths, `..` escapes, symlinks out, and
//! protected locations) and confirmed after open with [`fs_safe::confirm_open`]. SpanBay objects
//! pass through [`crate::agent_tools::spanbay::redact_for_model`] (`{{secret:name}}`, credential headers stripped, key-like
//! text masked). Every block escapes `</context>` to `<\/context>`.
//!
//! Budgets:
//! - SpanBay object `@` mention: [`MENTION_TOTAL`] in all, [`MENTION_BODY`] of body, no gateway
//!   exchange body. "Ask agent": [`ASK_TOTAL`] in all, [`ASK_BODY`] of body.
//! - Workspace file `@` mention: [`FILE_INLINE_MAX_BYTES`] (the attachments' `INLINE_TEXT_LIMIT`)
//!   per file and [`MESSAGE_FILE_INLINE_BUDGET`] of inline file content per message. Binary
//!   files, files over the per-file limit (without a fitting line range), and files that would
//!   exceed the per-message cap degrade to a path + size/line-count note telling the model to use
//!   `read_file`; items are never silently dropped.
//! - Workspace folder `@` mention: a gitignore-aware tree listing bounded by
//!   [`FOLDER_MAX_DEPTH`], [`FOLDER_MAX_ENTRIES`] and [`MENTION_TOTAL`].
//!
//! A mention is a user action, never a forced Ask.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use spanbay_agent::agent::attachments::INLINE_TEXT_LIMIT;
use spanbay_agent::agent::dto::{ContextField, ContextPayload, ContextRef, ContextUse};
use spanbay_agent::agent::tools::fs_safe;
use spanbay_agent_policy::path_guard::{
    PathGuard, ResolvedPath, approval_reason, canonical_workspace, check_workspace,
    relative_display,
};
use spanbay_agent_policy::untrusted::{envelope_tags, escape_closing_tag, sanitize_untrusted};
use spanbay_app_state::AppState;
use spanbay_attachments::count_lines;
use spanbay_base::error::AppError;
use spanbay_base::proxy_url;
use spanbay_base::secrets::redact_secrets;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::{
    AgentMessage, AgentRole, AgentSession, MessageContextRef, context_block_label, sanitize_attr,
};
use spanbay_model::items::{Flow, FlowStepKind, MockRouteType, MockServer};
use spanbay_model::models::{
    Environment, ExecutionHistoryEntry, FormPart, KeyValue, Request, RequestBody,
};
use spanbay_model::{EnvironmentId, HistoryEntryId, RequestId, WorkspaceId};
use spanbay_store::agent;

use crate::agent_tools::spanbay::{
    NamedSecret, all_secrets, is_credential_header, is_credential_row,
    redact_for_model_with_needles, row_value_shown, template_only, vault_redaction_needles,
    workspace_secrets,
};

/// Most bytes of a SpanBay object `@` mention.
const MENTION_TOTAL: usize = 8 * 1024;
/// Most bytes of a mentioned request's or response's body.
const MENTION_BODY: usize = 4 * 1024;
/// Most bytes of a body or exchange preview of "Ask agent".
const ASK_BODY: usize = 16 * 1024;
/// Most bytes of an "Ask agent" payload (the preview plus the facts around it).
const ASK_TOTAL: usize = 24 * 1024;
/// Longest value of one fact line.
const FACT_CHARS: usize = 400;
/// Maximum number of context items that may be attached to a single message.
pub const MAX_CONTEXTS_PER_MESSAGE: usize = 20;
/// Most bytes of one workspace file inlined into a `<context kind="file">` block (100 KiB).
pub const FILE_INLINE_MAX_BYTES: usize = INLINE_TEXT_LIMIT as usize;
/// Most total bytes of inlined workspace file content across all mentions in one message (256 KiB).
pub const MESSAGE_FILE_INLINE_BUDGET: usize = 256 * 1024;
/// Largest file scanned to count lines or extract a small requested line range (4 MiB).
const FILE_SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Prefix bytes read when sniffing whether a very large file is binary or UTF-8 text.
const FILE_SNIFF_BYTES: u64 = 64 * 1024;
/// Directories skipped by folder tree listings even without `.gitignore` (case-insensitive).
const FOLDER_SKIPPED_DIRS: [&str; 3] = [".git", "node_modules", "target"];
/// Maximum directory nesting included in a `<context kind="folder">` listing.
const FOLDER_MAX_DEPTH: usize = 3;
/// Maximum entries included in a `<context kind="folder">` listing.
const FOLDER_MAX_ENTRIES: usize = 200;
/// Maximum directory entries visited by a `<context kind="folder">` walk before stopping.
const FOLDER_MAX_VISITED: usize = 20_000;
/// Maximum flow steps summarized in a `<context kind="flow">` block.
const FLOW_MAX_STEPS: usize = 60;
/// Maximum mock routes summarized in a `<context kind="mock_server">` block.
const MOCK_MAX_ROUTES: usize = 60;
/// Recent turns loaded for a `<context kind="chat_session">` summary.
const CHAT_SESSION_RECENT_TURNS: u32 = 4;
/// Longest snippet of one message in a `<context kind="chat_session">` summary.
const CHAT_MSG_CHARS: usize = 500;
const fn total_budget(usage: ContextUse) -> usize {
    match usage {
        ContextUse::Mention => MENTION_TOTAL,
        ContextUse::AskAgent => ASK_TOTAL,
    }
}

const fn body_budget(usage: ContextUse) -> usize {
    match usage {
        ContextUse::Mention => MENTION_BODY,
        ContextUse::AskAgent => ASK_BODY,
    }
}

/// `text` cut to `budget` bytes at a character boundary, with a note of what was left out.
fn cut_body(text: &str, budget: usize) -> String {
    if text.len() <= budget {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(budget);
    format!("{}\n…[{} more bytes]", &text[..end], text.len() - end)
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// `Name: value` lines of the enabled headers a model may see (no credential header).
fn header_lines(headers: &[KeyValue]) -> String {
    headers
        .iter()
        .filter(|header| header.enabled && !is_credential_header(&header.key))
        .map(|header| format!("  {}: {}\n", header.key, cut(&header.value, FACT_CHARS)))
        .collect()
}

/// The body of a saved request as text, and its kind.
fn body_text(body: &RequestBody) -> Option<(&'static str, String)> {
    let form = |fields: &[KeyValue]| {
        fields
            .iter()
            .filter(|field| field.enabled)
            .map(|field| {
                format!(
                    "{}={}",
                    field.key,
                    row_value_shown(&field.key, &field.value, false)
                )
            })
            .collect::<Vec<_>>()
            .join("&")
    };
    match body {
        RequestBody::None => None,
        RequestBody::RawText { content, .. } => Some(("text", content.clone())),
        RequestBody::Json { content } => Some(("json", content.clone())),
        RequestBody::FormUrlEncoded { fields } => Some(("form", form(fields))),
        RequestBody::Multipart { parts } => Some((
            "multipart",
            parts
                .iter()
                .filter(|part: &&FormPart| part.enabled)
                .map(|part| match &part.file_path {
                    Some(path) => format!("{}=<file {path}>", part.key),
                    None => format!(
                        "{}={}",
                        part.key,
                        row_value_shown(&part.key, &part.value, false)
                    ),
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )),
        RequestBody::Graphql {
            query,
            variables_json,
            ..
        } => Some((
            "graphql",
            format!("{query}\n{}", variables_json.as_deref().unwrap_or_default()),
        )),
        RequestBody::Binary { file_path, .. } => Some(("binary", format!("<file {file_path}>"))),
    }
}

fn request_text(request: &Request, body_budget: usize) -> String {
    let url = proxy_url::split(&request.url).masked;
    let mut text = format!("{} {url}\n", request.method.as_str());
    let headers = header_lines(&request.headers);
    if !headers.is_empty() {
        text.push_str("Headers:\n");
        text.push_str(&headers);
    }
    if let Some((kind, body)) = body_text(&request.body) {
        text.push_str(&format!(
            "Body ({kind}, {} bytes):\n{}\n",
            body.len(),
            cut_body(&body, body_budget)
        ));
    }
    text
}

fn history_text(entry: &ExecutionHistoryEntry, body_budget: usize) -> String {
    let url = proxy_url::split(&entry.request_url).masked;
    let mut text = format!(
        "{} {url}\nStatus: {} {}\nTime: {} ms, {} bytes, {} attempt(s)\n",
        entry.method.as_str(),
        entry.status_code,
        entry.status_text,
        entry.elapsed_ms,
        entry.body_size_bytes,
        entry.attempt_count
    );
    if !entry.environment_name.is_empty() {
        text.push_str(&format!("Environment: {}\n", entry.environment_name));
    }
    if let Some(message) = &entry.error_message {
        text.push_str(&format!("Error: {}\n", cut(message, FACT_CHARS)));
    }
    if let Some(sent) = &entry.sent_request {
        let headers = header_lines(&sent.headers);
        if !headers.is_empty() {
            text.push_str("Request headers:\n");
            text.push_str(&headers);
        }
        if !sent.body_preview.is_empty() {
            text.push_str(&format!(
                "Request body:\n{}\n",
                cut_body(&sent.body_preview, body_budget)
            ));
        }
    }
    let headers = header_lines(&entry.response_headers);
    if !headers.is_empty() {
        text.push_str("Response headers:\n");
        text.push_str(&headers);
    }
    if !entry.response_body_preview.is_empty() {
        text.push_str(&format!(
            "Response body preview:\n{}\n",
            cut_body(&entry.response_body_preview, body_budget)
        ));
    }
    text
}

fn facts_text(fields: &[ContextField]) -> String {
    fields
        .iter()
        .map(|field| format!("{}: {}\n", field.name, cut(&field.value, FACT_CHARS)))
        .collect()
}

fn environment_text(env: &Environment) -> String {
    let mut text = format!("Environment: {}\n", env.name);
    if env.confirm_before_send {
        let scope = if env.confirm_safe_methods {
            "all methods"
        } else {
            "non-safe methods"
        };
        let _ = writeln!(text, "Guard: confirm before send ({scope})");
    }
    if !env.proxy_url.is_empty() {
        let masked = proxy_url::split(&env.proxy_url).masked;
        let _ = writeln!(text, "Proxy: {}", cut(&masked, FACT_CHARS));
    }
    if !env.declared_hosts.is_empty() {
        let _ = writeln!(text, "Declared hosts: {}", env.declared_hosts.join(", "));
    }
    if env.variables.is_empty() {
        text.push_str("Variables: (none)\n");
        return text;
    }
    text.push_str("Variables:\n");
    for var in &env.variables {
        let status = if var.enabled { "" } else { " (disabled)" };
        let shown = if var.is_secret {
            let has_value = var.value.as_deref().is_some_and(|value| !value.is_empty());
            if has_value {
                format!("{{{{secret:{}}}}}", var.key)
            } else {
                "<secret: unset>".to_owned()
            }
        } else {
            let effective = var
                .local_value
                .as_deref()
                .or(var.value.as_deref())
                .unwrap_or("");
            if is_credential_row(&var.key, false) && !template_only(effective) {
                "<redacted>".to_owned()
            } else {
                cut(effective, FACT_CHARS)
            }
        };
        let note = if var.note.trim().is_empty() {
            String::new()
        } else {
            format!("  # {}", cut(var.note.trim(), 120))
        };
        let _ = writeln!(text, "  {} = {shown}{status}{note}", var.key);
    }
    text
}

fn flow_text(flow: &Flow) -> String {
    let mut text = format!("Flow: {}\n", flow.name);
    if !flow.description.trim().is_empty() {
        let _ = writeln!(
            text,
            "Description: {}",
            cut(flow.description.trim(), FACT_CHARS)
        );
    }
    let _ = writeln!(
        text,
        "Steps: {}, cookie session: {}",
        flow.steps.len(),
        flow.options.cookie_session
    );
    if !flow.options.initial_variables.is_empty() {
        text.push_str("Initial variables:\n");
        for (key, value) in &flow.options.initial_variables {
            let shown = if is_credential_row(key, false) && !template_only(value) {
                "<redacted>".to_owned()
            } else {
                cut(value, FACT_CHARS)
            };
            let _ = writeln!(text, "  {key} = {shown}");
        }
    }
    let mut steps: Vec<_> = flow.steps.iter().collect();
    steps.sort_by_key(|step| (step.position, step.id.as_str()));
    for (index, step) in steps.iter().take(FLOW_MAX_STEPS).enumerate() {
        let kind = match step.step_kind {
            FlowStepKind::Request => "request",
            FlowStepKind::Condition => "condition",
            FlowStepKind::Join => "join",
        };
        let target = match (&step.method_override, &step.url_override) {
            (Some(method), Some(url)) => {
                let safe_url = proxy_url::split(url).masked;
                format!(" [{} {}]", method.as_str(), cut(&safe_url, 160))
            }
            (None, Some(url)) => {
                let safe_url = proxy_url::split(url).masked;
                format!(" [{}]", cut(&safe_url, 160))
            }
            _ if !step.request_id.trim().is_empty() => format!(" [req:{}]", step.request_id.trim()),
            _ => String::new(),
        };
        let mut details = Vec::new();
        if !step.condition_expression.trim().is_empty() {
            details.push(format!("if {}", cut(step.condition_expression.trim(), 80)));
        }
        if !step.extractions.is_empty() {
            details.push(format!("{} extract(s)", step.extractions.len()));
        }
        if !step.assertions.is_empty() {
            details.push(format!("{} assert(s)", step.assertions.len()));
        }
        if !step.branches.is_empty() {
            let labels: Vec<_> = step
                .branches
                .iter()
                .map(|branch| cut(&branch.label, 40))
                .collect();
            details.push(format!("branches: {}", labels.join(", ")));
        }
        if !step.depends_on.is_empty() {
            details.push(format!("after: {}", step.depends_on.join(",")));
        }
        let suffix = if details.is_empty() {
            String::new()
        } else {
            format!(" ({})", details.join("; "))
        };
        let _ = writeln!(
            text,
            "  {}. [{kind}] {}{target}{suffix}",
            index + 1,
            step.name
        );
    }
    if steps.len() > FLOW_MAX_STEPS {
        let _ = writeln!(text, "  …[{} more step(s)]", steps.len() - FLOW_MAX_STEPS);
    }
    text
}

fn mock_server_text(server: &MockServer) -> String {
    let mut text = format!("Mock server: {}\nPort: {}", server.name, server.port);
    if !server.endpoint_prefix.trim().is_empty() {
        let _ = write!(text, ", prefix: {}", server.endpoint_prefix.trim());
    }
    if server.latency_ms > 0 {
        let _ = write!(text, ", latency: {} ms", server.latency_ms);
    }
    let _ = writeln!(text, ", CORS: {}", server.cors_enabled);
    if server.proxy_enabled && !server.proxy_base_url.trim().is_empty() {
        let masked = proxy_url::split(server.proxy_base_url.trim()).masked;
        let _ = writeln!(text, "Proxy fallback: {}", cut(&masked, FACT_CHARS));
    }
    let headers = header_lines(&server.headers);
    if !headers.is_empty() {
        text.push_str("Global headers:\n");
        text.push_str(&headers);
    }
    if !server.data_buckets.is_empty() {
        let names: Vec<_> = server
            .data_buckets
            .iter()
            .map(|bucket| cut(&bucket.name, 60))
            .collect();
        let _ = writeln!(text, "Data buckets: {}", names.join(", "));
    }
    if !server.callbacks.is_empty() {
        let names: Vec<_> = server
            .callbacks
            .iter()
            .map(|cb| {
                let safe_url = proxy_url::split(&cb.url).masked;
                format!(
                    "{} ({} {})",
                    cut(&cb.name, 40),
                    cb.method.as_str(),
                    cut(&safe_url, 80)
                )
            })
            .collect();
        let _ = writeln!(text, "Callbacks: {}", names.join(", "));
    }
    let mut routes: Vec<_> = server.routes.iter().collect();
    routes.sort_by_key(|route| (route.position, route.id.as_str()));
    let _ = writeln!(text, "Routes ({}):", routes.len());
    for route in routes.iter().take(MOCK_MAX_ROUTES) {
        let disabled = if route.enabled { "" } else { " [disabled]" };
        let kind = match route.route_type {
            MockRouteType::Http => "",
            MockRouteType::Crud => " [crud]",
        };
        let statuses: Vec<_> = route
            .responses
            .iter()
            .take(5)
            .map(|resp| {
                if resp.label.trim().is_empty() {
                    resp.status_code.to_string()
                } else {
                    format!("{} {}", resp.status_code, cut(resp.label.trim(), 30))
                }
            })
            .collect();
        let resp_summary = if statuses.is_empty() {
            String::new()
        } else {
            format!(" -> {}", statuses.join(" | "))
        };
        let desc = if route.description.trim().is_empty() {
            String::new()
        } else {
            format!(" — {}", cut(route.description.trim(), 100))
        };
        let _ = writeln!(
            text,
            "  {} {}{kind}{disabled}{resp_summary}{desc}",
            route.method.to_ascii_uppercase(),
            route.path
        );
    }
    if routes.len() > MOCK_MAX_ROUTES {
        let _ = writeln!(
            text,
            "  …[{} more route(s)]",
            routes.len() - MOCK_MAX_ROUTES
        );
    }
    text
}

fn chat_session_text(session: &AgentSession, messages: &[AgentMessage], has_older: bool) -> String {
    let mut text = format!("Chat session: {}\n", session.title);
    if let Some(target) = &session.target {
        let _ = writeln!(text, "Model: {}", target.label());
    }
    if let Some(dir) = &session.workspace_dir {
        let _ = writeln!(text, "Folder: {dir}");
    }
    if has_older {
        text.push_str("(Showing most recent turns only.)\n");
    }
    let mut wrote_any = false;
    for message in messages {
        let role = match message.role {
            AgentRole::Summary => "Summary",
            AgentRole::User => "User",
            AgentRole::Assistant => "Assistant",
            AgentRole::Tool => continue,
        };
        let snippet: String = if message.role == AgentRole::User {
            message
                .user_authored_texts()
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            message
                .parts
                .iter()
                .filter_map(|part| match part {
                    HubPart::Text { text, .. } if label_of(text).is_none() => Some(text.trim()),
                    _ => None,
                })
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        if snippet.is_empty() {
            continue;
        }
        if !wrote_any {
            text.push_str("Recent messages:\n");
            wrote_any = true;
        }
        let _ = writeln!(text, "  {role}: {}", cut(&snippet, CHAT_MSG_CHARS));
    }
    if !wrote_any {
        text.push_str("Recent messages: (none)\n");
    }
    text
}

struct MentionWorkspace {
    root: PathBuf,
    guard: PathGuard,
    trusted: bool,
}

impl MentionWorkspace {
    fn new(state: &AppState, workspace_dir: Option<&str>) -> Result<Self, AppError> {
        let dir = workspace_dir
            .filter(|dir| !dir.trim().is_empty())
            .ok_or_else(|| {
                AppError::validation(
                    "Cannot mention a workspace file or folder: this chat is not bound to a folder.",
                )
            })?;
        let root = canonical_workspace(Path::new(dir))?;
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        check_workspace(&root, home.as_deref(), None)?;
        let guard = PathGuard::for_process(state.data_dirs().map(|dirs| dirs.root.as_path()));
        if guard.denies(&root) {
            return Err(AppError::validation(
                "The session workspace folder is a protected location and cannot be accessed.",
            ));
        }
        let trusted = super::trust::folder_pinned(state, &root);
        Ok(Self {
            root,
            guard,
            trusted,
        })
    }
}

struct ContextBatch<'a> {
    state: &'a AppState,
    workspace_dir: Option<&'a str>,
    bound_workspace_id: Option<&'a str>,
    vault_needles: &'a [String],
    workspace: Option<MentionWorkspace>,
    workspace_secrets: Option<Vec<NamedSecret>>,
    all_secrets: Option<Vec<NamedSecret>>,
}

impl<'a> ContextBatch<'a> {
    fn new(
        state: &'a AppState,
        workspace_dir: Option<&'a str>,
        bound_workspace_id: Option<&'a str>,
        vault_needles: &'a [String],
    ) -> Self {
        Self {
            state,
            workspace_dir,
            bound_workspace_id,
            vault_needles,
            workspace: None,
            workspace_secrets: None,
            all_secrets: None,
        }
    }

    fn workspace(&mut self) -> Result<&MentionWorkspace, AppError> {
        match &mut self.workspace {
            Some(workspace) => Ok(workspace),
            slot @ None => Ok(slot.insert(MentionWorkspace::new(self.state, self.workspace_dir)?)),
        }
    }

    fn workspace_secrets(
        &mut self,
        store: &spanbay_store::DbConnection,
        workspace_id: &str,
    ) -> Result<&[NamedSecret], AppError> {
        // Every workspace ref passes require_bound_workspace, so one snapshot covers the batch.
        match &mut self.workspace_secrets {
            Some(secrets) => Ok(secrets),
            slot @ None => Ok(slot.insert(workspace_secrets(store, workspace_id)?)),
        }
    }

    fn all_secrets(
        &mut self,
        store: &spanbay_store::DbConnection,
    ) -> Result<&[NamedSecret], AppError> {
        match &mut self.all_secrets {
            Some(secrets) => Ok(secrets),
            slot @ None => Ok(slot.insert(all_secrets(store)?)),
        }
    }
}

/// Checks that `raw` is a non-absolute workspace-relative path, resolves and canonicalizes it
/// inside the session's bound `workspace_dir`, and rejects escapes, symlinks out, and
/// [`PathGuard`]-denied locations.
fn confine_workspace_path(
    workspace: &MentionWorkspace,
    raw: &str,
    allow_root: bool,
) -> Result<ResolvedPath, AppError> {
    if !allow_root && raw.is_empty() {
        return Err(AppError::validation("Mentioned file path cannot be empty."));
    }
    let candidate = if raw.is_empty() { "." } else { raw };
    if Path::new(candidate).is_absolute() {
        return Err(AppError::validation(format!(
            "Mentioned path '{raw}' must be relative to the session workspace folder."
        )));
    }
    workspace
        .guard
        .resolve_plain_with_requested(&workspace.root, candidate, false)
}

/// `Some(&str)` when `bytes` are valid UTF-8 with no NUL byte.
fn decode_utf8_text(bytes: &[u8]) -> Option<&str> {
    (!bytes.contains(&0))
        .then(|| std::str::from_utf8(bytes).ok())
        .flatten()
}

/// Whether a truncated byte prefix looks like UTF-8 text (no NUL byte and no invalid UTF-8
/// sequence, tolerating an incomplete trailing multi-byte sequence at the buffer boundary).
fn looks_like_utf8_prefix(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none(),
    }
}

fn file_label(rel: &str, line_start: Option<u32>, line_end: Option<u32>) -> String {
    match (line_start, line_end) {
        (None, None) => rel.to_owned(),
        (Some(start), Some(end)) if start == end => format!("{rel}:{start}"),
        (Some(start), Some(end)) => format!("{rel}:{start}-{end}"),
        (Some(start), None) => format!("{rel}:{start}-"),
        (None, Some(end)) => format!("{rel}:1-{end}"),
    }
}

/// Extracts 1-based inclusive `[line_start..=line_end]` from `text`.
/// Returns `(actual_start, actual_end, sliced_content)` or `None` when `start` is past EOF.
fn slice_lines(
    text: &str,
    line_start: Option<u32>,
    line_end: Option<u32>,
) -> Option<(usize, usize, String)> {
    let start = line_start.unwrap_or(1) as usize;
    let end = line_end.map(|value| value as usize);
    let mut out = String::new();
    let mut first = None;
    let mut last = 0usize;
    for (index, line) in text.lines().enumerate() {
        let line_no = index + 1;
        if line_no < start {
            continue;
        }
        if end.is_some_and(|limit| line_no > limit) {
            break;
        }
        if first.is_none() {
            first = Some(line_no);
        }
        last = line_no;
        out.push_str(line);
        out.push('\n');
    }
    first.map(|first| (first, last, out))
}

/// Wraps workspace file/folder content in a `<context>` block; when the folder is not trusted
/// (`!folder_pinned`), sanitizes hidden Unicode controls and fences the body inside an
/// `<external_data>` envelope matching how the file tools guard untrusted folders.
fn wrap_workspace_payload(
    kind: &str,
    source: &str,
    label: &str,
    body: String,
    trusted: bool,
) -> ContextPayload {
    if trusted {
        let clean_label = cut(&sanitize_attr(label), 120);
        return ContextPayload {
            text: tagged(kind, None, &clean_label, &body),
            label: clean_label,
        };
    }
    let safe_label = cut(&sanitize_attr(&sanitize_untrusted(label)), 120);
    let clean_body = sanitize_untrusted(&body);
    let (open, close) = envelope_tags(source);
    let inner = clean_body.trim_end_matches('\n');
    let wrapped = format!("{open}\n{inner}\n{close}\n");
    ContextPayload {
        text: tagged(kind, None, &safe_label, &wrapped),
        label: safe_label,
    }
}

/// Confirms an already opened mention file handle is still inside `canonical_root`, not denied by
/// `guard`, not sensitive per [`approval_reason`] (closing the TOCTOU window where a symlink is
/// swapped to `.env` between check and `File::open`), and still the same file identity on disk.
fn confirm_mention_open(
    file: &File,
    path: &Path,
    canonical_root: &Path,
    guard: &PathGuard,
    rel: &str,
) -> Result<(), AppError> {
    fs_safe::confirm_open(file, path, |now| {
        if !now.starts_with(canonical_root) || guard.denies(now) {
            return Err(AppError::validation(format!(
                "'{rel}' points outside the workspace or at a protected location and was not read."
            )));
        }
        if let Some(reason) = approval_reason(canonical_root, now, false) {
            return Err(AppError::validation(format!(
                "'{rel}' resolved to a sensitive file ({reason}) and was not read."
            )));
        }
        Ok(())
    })
}

fn build_file(
    workspace: &MentionWorkspace,
    path: &str,
    line_start: Option<u32>,
    line_end: Option<u32>,
    vault_needles: &[String],
    remaining_file_budget: &mut usize,
) -> Result<ContextPayload, AppError> {
    if line_start == Some(0) || line_end == Some(0) {
        return Err(AppError::validation(
            "line_start and line_end are 1-based and must be >= 1.",
        ));
    }
    if let (Some(start), Some(end)) = (line_start, line_end)
        && start > end
    {
        return Err(AppError::validation(format!(
            "line_start ({start}) cannot be greater than line_end ({end})."
        )));
    }
    let resolved_path = confine_workspace_path(workspace, path, false)?;
    let resolved = resolved_path.canonical;
    let canonical_root = &workspace.root;
    let guard = &workspace.guard;
    let rel = relative_display(canonical_root, &resolved);
    // Stat via lstat BEFORE opening so FIFOs, sockets, and devices never block `File::open`.
    let pre_meta = std::fs::symlink_metadata(&resolved)
        .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
    if pre_meta.file_type().is_dir() {
        return Err(AppError::validation(format!(
            "'{rel}' is a folder; mention it as a folder context instead."
        )));
    }
    if !pre_meta.file_type().is_file() {
        return Err(AppError::validation(format!(
            "'{rel}' is not a regular file."
        )));
    }
    let trusted = workspace.trusted;
    let label = file_label(&rel, line_start, line_end);
    // Sensitive files (`.env*`, `.git/config`, `id_*`, `*.pem`, `.npmrc`, …) must never be
    // inlined via `@file`; withhold content so the model must use `read_file` (forced approval).
    if let Some(reason) = approval_reason(canonical_root, &resolved_path.requested, false)
        .or_else(|| approval_reason(canonical_root, &resolved, false))
    {
        let body = format!(
            "Path: {rel} (withheld: {reason}). Use the read_file tool to request access with user approval.\n"
        );
        return Ok(wrap_workspace_payload(
            "file",
            "mention_file",
            &label,
            body,
            trusted,
        ));
    }
    let has_range = line_start.is_some() || line_end.is_some();
    let budget_consumed = *remaining_file_budget < MESSAGE_FILE_INLINE_BUDGET;
    // Once the per-message inline budget is exhausted — or earlier files already consumed part
    // of it and this otherwise-inlinable whole file exceeds what remains — skip opening/reading
    // the file and emit a path-only note. A file larger than the 100 KiB per-file limit takes
    // the normal oversize / binary path while budget still remains.
    if *remaining_file_budget == 0
        || (budget_consumed
            && !has_range
            && pre_meta.len() <= FILE_INLINE_MAX_BYTES as u64
            && pre_meta.len() > *remaining_file_budget as u64)
    {
        let body = format!(
            "Path: {rel} ({} bytes — omitted inline because the {} KiB per-message file budget was reached). Use the read_file tool to read this file.\n",
            pre_meta.len(),
            MESSAGE_FILE_INLINE_BUDGET / 1024
        );
        return Ok(wrap_workspace_payload(
            "file",
            "mention_file",
            &label,
            body,
            trusted,
        ));
    }

    let mut file =
        File::open(&resolved).map_err(|error| AppError::io(format!("{rel}: {error}")))?;
    confirm_mention_open(&file, &resolved, canonical_root, guard, &rel)?;
    let meta = file
        .metadata()
        .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
    if !meta.is_file() {
        return Err(AppError::validation(format!(
            "'{rel}' is not a regular file."
        )));
    }
    let size_bytes = meta.len();

    let body = if size_bytes <= FILE_INLINE_MAX_BYTES as u64 {
        let mut bytes = Vec::with_capacity(usize::try_from(size_bytes).unwrap_or(0));
        file.by_ref()
            .take(FILE_INLINE_MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
        if bytes.len() > FILE_INLINE_MAX_BYTES {
            format!(
                "Path: {rel} ({size_bytes} bytes — exceeds {} KiB inline limit). Use the read_file tool to read this file.\n",
                FILE_INLINE_MAX_BYTES / 1024
            )
        } else if let Some(text) = decode_utf8_text(&bytes) {
            let total_lines = count_lines(&bytes);
            render_inlinable_text(
                &rel,
                size_bytes,
                total_lines,
                text,
                line_start,
                line_end,
                vault_needles,
                remaining_file_budget,
            )
        } else {
            format!(
                "Path: {rel} ({size_bytes} bytes, binary or non-UTF-8 file — not inlined). Use the read_file tool if supported.\n"
            )
        }
    } else if size_bytes <= FILE_SCAN_MAX_BYTES {
        let mut bytes = Vec::with_capacity(usize::try_from(size_bytes).unwrap_or(0));
        file.by_ref()
            .take(FILE_SCAN_MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
        if let Some(text) = decode_utf8_text(&bytes) {
            let total_lines = count_lines(&bytes);
            if has_range {
                render_inlinable_text(
                    &rel,
                    size_bytes,
                    total_lines,
                    text,
                    line_start,
                    line_end,
                    vault_needles,
                    remaining_file_budget,
                )
            } else {
                format!(
                    "Path: {rel} ({size_bytes} bytes, {total_lines} lines — exceeds {} KiB inline limit). Use the read_file tool to read ranges of this file.\n",
                    FILE_INLINE_MAX_BYTES / 1024
                )
            }
        } else {
            format!(
                "Path: {rel} ({size_bytes} bytes, binary or non-UTF-8 file — not inlined). Use the read_file tool if supported.\n"
            )
        }
    } else {
        let mut prefix = Vec::with_capacity(usize::try_from(FILE_SNIFF_BYTES).unwrap_or(0));
        file.by_ref()
            .take(FILE_SNIFF_BYTES)
            .read_to_end(&mut prefix)
            .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
        if looks_like_utf8_prefix(&prefix) {
            format!(
                "Path: {rel} ({size_bytes} bytes — exceeds {} KiB inline limit). Use the read_file tool to read ranges of this file.\n",
                FILE_INLINE_MAX_BYTES / 1024
            )
        } else {
            format!(
                "Path: {rel} ({size_bytes} bytes, binary or non-UTF-8 file — not inlined). Use the read_file tool if supported.\n"
            )
        }
    };

    Ok(wrap_workspace_payload(
        "file",
        "mention_file",
        &label,
        body,
        trusted,
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_inlinable_text(
    rel: &str,
    size_bytes: u64,
    total_lines: u32,
    text: &str,
    line_start: Option<u32>,
    line_end: Option<u32>,
    vault_needles: &[String],
    remaining_file_budget: &mut usize,
) -> String {
    if line_start.is_some() || line_end.is_some() {
        let Some((first, last, sliced)) = slice_lines(text, line_start, line_end) else {
            return format!(
                "Path: {rel} ({total_lines} lines; requested line range is past end of file). Use the read_file tool to inspect it.\n"
            );
        };
        if sliced.len() > FILE_INLINE_MAX_BYTES {
            return format!(
                "Path: {rel} ({size_bytes} bytes, {total_lines} lines; requested lines {first}-{last} exceed {} KiB inline limit). Use the read_file tool to read ranges of this file.\n",
                FILE_INLINE_MAX_BYTES / 1024
            );
        }
        let redacted = redact_secrets(&sliced, vault_needles);
        if redacted.len() > *remaining_file_budget {
            return format!(
                "Path: {rel} (lines {first}-{last} of {total_lines}, {size_bytes} bytes — omitted inline because the {} KiB per-message file budget was reached). Use the read_file tool to read this file.\n",
                MESSAGE_FILE_INLINE_BUDGET / 1024
            );
        }
        *remaining_file_budget -= redacted.len();
        return format!("Path: {rel} (lines {first}-{last} of {total_lines})\n\n{redacted}");
    }
    let redacted = redact_secrets(text, vault_needles);
    if redacted.len() > *remaining_file_budget {
        return format!(
            "Path: {rel} ({size_bytes} bytes, {total_lines} lines — omitted inline because the {} KiB per-message file budget was reached). Use the read_file tool to read this file.\n",
            MESSAGE_FILE_INLINE_BUDGET / 1024
        );
    }
    *remaining_file_budget -= redacted.len();
    let trailing = if redacted.is_empty() || redacted.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("Path: {rel} ({size_bytes} bytes, {total_lines} lines)\n\n{redacted}{trailing}")
}

fn is_skipped_folder_name(name: &std::ffi::OsStr) -> bool {
    FOLDER_SKIPPED_DIRS
        .iter()
        .any(|skip| name.eq_ignore_ascii_case(skip))
}

fn build_folder(workspace: &MentionWorkspace, path: &str) -> Result<ContextPayload, AppError> {
    build_folder_with_visit_cap(workspace, path, FOLDER_MAX_VISITED)
}

fn build_folder_with_visit_cap(
    workspace: &MentionWorkspace,
    path: &str,
    max_visited: usize,
) -> Result<ContextPayload, AppError> {
    let resolved_path = confine_workspace_path(workspace, path, true)?;
    let resolved = resolved_path.canonical;
    let canonical_root = &workspace.root;
    let rel = relative_display(canonical_root, &resolved);
    let meta = std::fs::symlink_metadata(&resolved)
        .map_err(|error| AppError::io(format!("{rel}: {error}")))?;
    if !meta.file_type().is_dir() {
        return Err(AppError::validation(format!("'{rel}' is not a folder.")));
    }
    // Reject directly selecting excluded dirs (`.git`, `node_modules`, `target` — case-insensitive),
    // sensitive dirs (`.env*`, …), or any gitignored directory below the workspace.
    for candidate in [&resolved_path.requested, &resolved] {
        let Ok(relative) = candidate.strip_prefix(canonical_root) else {
            return Err(AppError::validation(format!(
                "'{rel}' could not be verified inside the workspace and cannot be mentioned."
            )));
        };
        for component in relative.components() {
            if let Component::Normal(name) = component
                && is_skipped_folder_name(name)
            {
                return Err(AppError::validation(format!(
                    "'{rel}' is an excluded directory and cannot be mentioned."
                )));
            }
        }
    }
    if approval_reason(canonical_root, &resolved_path.requested, false).is_some()
        || approval_reason(canonical_root, &resolved, false).is_some()
    {
        return Err(AppError::validation(format!(
            "'{rel}' is a protected directory and cannot be mentioned."
        )));
    }
    if resolved != *canonical_root
        && super::workspace_info::is_dir_ignored(canonical_root, &resolved)
    {
        return Err(AppError::validation(format!(
            "'{rel}' is ignored by .gitignore and cannot be mentioned."
        )));
    }

    let visited = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&visited);
    let filter_guard = workspace.guard.clone();
    let filter_root = workspace.root.clone();
    let mut builder = super::workspace_info::workspace_walk_builder(&resolved);
    let walker = builder
        .max_depth(Some(FOLDER_MAX_DEPTH))
        .sort_by_file_name(std::cmp::Ord::cmp)
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            // Yield a sentinel once the visit cap is reached so the loop breaks cleanly even if
            // every subsequent entry would have been filtered out.
            if seen.fetch_add(1, Ordering::Relaxed) >= max_visited {
                return true;
            }
            let Some(ft) = entry.file_type() else {
                return false;
            };
            if ft.is_symlink() || filter_guard.denies(entry.path()) {
                return false;
            }
            if ft.is_dir() && is_skipped_folder_name(entry.file_name()) {
                return false;
            }
            if approval_reason(&filter_root, entry.path(), false).is_some() {
                return false;
            }
            true
        })
        .build();

    let mut entries = Vec::new();
    let mut truncated = false;
    for result in walker {
        let Ok(entry) = result else { continue };
        if entry.depth() == 0 {
            continue;
        }
        if visited.load(Ordering::Relaxed) > max_visited {
            truncated = true;
            break;
        }
        let Some(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() && !ft.is_file() {
            continue;
        }
        if entries.len() >= FOLDER_MAX_ENTRIES {
            truncated = true;
            break;
        }
        let sub = entry.path().strip_prefix(&resolved).unwrap_or(entry.path());
        let mut display = sub
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if ft.is_dir() {
            display.push('/');
        }
        entries.push(display);
    }

    let label = if rel == "." {
        "Folder: .".to_owned()
    } else {
        format!("Folder: {rel}/")
    };
    let mut body = format!("{label} (depth <= {FOLDER_MAX_DEPTH})\n");
    if entries.is_empty() {
        body.push_str("  (empty)\n");
    } else {
        for entry in &entries {
            let _ = writeln!(body, "  {entry}");
        }
    }
    if truncated {
        body.push_str("…[more entries omitted; use list_dir or glob_files to explore further]\n");
    }
    // Truncate body BEFORE wrapping in `<external_data>` and `<context>` so tags stay closed.
    let mut body = cut_body(&body, MENTION_TOTAL);
    if !body.ends_with('\n') {
        body.push('\n');
    }
    Ok(wrap_workspace_payload(
        "folder",
        "mention_folder",
        &label,
        body,
        workspace.trusted,
    ))
}

/// A tagged text part around `text`; `id` names the stored object, so the model can read it again
/// with its tools (`get_trace` for a history row, `get_request` for a request). A closing tag
/// inside `text` (a response body is untrusted) is escaped, so the block ends only where it was
/// made to and no text inside it reads as another block.
fn tagged(kind: &str, id: Option<&str>, label: &str, text: &str) -> String {
    let kind = sanitize_attr(kind);
    let label = sanitize_attr(label);
    let id = id.map_or_else(String::new, |id| format!(" id=\"{}\"", sanitize_attr(id)));
    let text = escape_closing_tag(text, "context");
    format!("<context kind=\"{kind}\"{id} label=\"{label}\">\n{text}</context>")
}

/// The label of a tagged context part made by [`tagged`]; `None` for any other text.
pub(super) fn label_of(text: &str) -> Option<&str> {
    context_block_label(text)
}

/// The chip text and the redacted, tagged payload of `reference` for `usage`, given what the
/// store holds. `secrets` are the secret variables of the object's workspace(s); `vault_needles`
/// are the expanded Vault redaction needles.
fn render(
    reference: &ContextRef,
    request: Option<&Request>,
    entry: Option<&ExecutionHistoryEntry>,
    secrets: &[NamedSecret],
    vault_needles: &[String],
    usage: ContextUse,
) -> ContextPayload {
    let id = match reference {
        ContextRef::Request { request_id, .. } => Some(request_id.trim()),
        ContextRef::History { history_id, .. } => Some(history_id.trim()),
        _ => None,
    };
    let (kind, label, text) = match reference {
        ContextRef::Request { .. } => {
            let request = request.map(|request| {
                (
                    format!("Request: {} {}", request.method.as_str(), request.name),
                    request_text(request, body_budget(usage)),
                )
            });
            let (label, text) = request.unwrap_or_default();
            ("request", label, text)
        }
        ContextRef::History { .. } => {
            let (label, text) = entry
                .map(|entry| {
                    (
                        format!(
                            "Response: {} {} {}",
                            entry.method.as_str(),
                            cut(&entry.request_name, 60),
                            entry.status_code
                        ),
                        history_text(entry, body_budget(usage)),
                    )
                })
                .unwrap_or_default();
            ("history", label, text)
        }
        ContextRef::Gateway {
            label,
            fields,
            exchange,
        } => {
            let mut text = facts_text(fields);
            if usage == ContextUse::AskAgent
                && let Some(exchange) = exchange
            {
                text.push_str("Exchange:\n");
                text.push_str(&cut_body(exchange, body_budget(usage)));
                text.push('\n');
            }
            ("gateway", label.clone(), text)
        }
        ContextRef::Probe {
            provider,
            check,
            status,
            latency_ms,
        } => (
            "probe",
            format!("Probe: {check} {status}"),
            facts_text(&[
                ContextField {
                    name: "provider".to_owned(),
                    value: provider.clone(),
                },
                ContextField {
                    name: "check".to_owned(),
                    value: check.clone(),
                },
                ContextField {
                    name: "status".to_owned(),
                    value: status.clone(),
                },
                ContextField {
                    name: "latency".to_owned(),
                    value: latency_ms.map_or_else(|| "n/a".to_owned(), |ms| format!("{ms} ms")),
                },
            ]),
        ),
        ContextRef::Assertion {
            assertion,
            expected,
            actual,
            response_summary,
        } => {
            let mut text = facts_text(&[
                ContextField {
                    name: "assertion".to_owned(),
                    value: assertion.clone(),
                },
                ContextField {
                    name: "expected".to_owned(),
                    value: expected.clone(),
                },
                ContextField {
                    name: "actual".to_owned(),
                    value: actual.clone(),
                },
            ]);
            // The response is the evidence: a block of its own, cut to the body budget, not a fact line.
            if !response_summary.trim().is_empty() {
                text.push_str("Response:\n");
                text.push_str(&cut_body(response_summary, body_budget(usage)));
                text.push('\n');
            }
            (
                "assertion",
                format!("Assertion failed: {}", cut(assertion, 60)),
                text,
            )
        }
        ContextRef::File { .. }
        | ContextRef::Folder { .. }
        | ContextRef::Environment { .. }
        | ContextRef::Flow { .. }
        | ContextRef::MockServer { .. }
        | ContextRef::ChatSession { .. } => {
            // Handled directly by `build_with_budget` (they load their own typed data or read disk).
            ("unknown", String::new(), String::new())
        }
    };
    render_redacted(kind, id, &label, &text, secrets, vault_needles, usage)
}

/// External-data envelope source name for context kinds carrying remote responses, model output,
/// gateway traffic, or assertion messages.
fn external_source_for_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "history" => Some("mention_history"),
        "chat_session" => Some("mention_chat_session"),
        "gateway" => Some("mention_gateway"),
        "assertion" => Some("mention_assertion"),
        _ => None,
    }
}

/// Redacts and truncates `text` BEFORE wrapping in `<context …>…</context>` so the closing tag is
/// never truncated off. External context kinds are also sanitized for hidden Unicode controls and
/// fenced inside `<external_data>`.
fn render_redacted(
    kind: &str,
    id: Option<&str>,
    label: &str,
    text: &str,
    secrets: &[NamedSecret],
    vault_needles: &[String],
    usage: ContextUse,
) -> ContextPayload {
    let external_source = external_source_for_kind(kind);
    let redacted_label = redact_for_model_with_needles(label, secrets, vault_needles, usize::MAX);
    let clean_label = if external_source.is_some() {
        sanitize_untrusted(&redacted_label)
    } else {
        std::borrow::Cow::Borrowed(redacted_label.as_str())
    };
    let safe_label = cut(&sanitize_attr(&clean_label), 120);
    let body = if let Some(source) = external_source {
        let (open, close) = envelope_tags(source);
        let wrapper_overhead =
            tagged(kind, id, &safe_label, "").len() + open.len() + close.len() + 4;
        let body_cap = total_budget(usage).saturating_sub(wrapper_overhead);
        let clean_text = sanitize_untrusted(text);
        let redacted = redact_for_model_with_needles(&clean_text, secrets, vault_needles, body_cap);
        let inner = redacted.trim_end_matches('\n');
        format!("{open}\n{inner}\n{close}\n")
    } else {
        let wrapper_overhead = tagged(kind, id, &safe_label, "").len() + 1;
        let body_cap = total_budget(usage).saturating_sub(wrapper_overhead);
        let mut body = redact_for_model_with_needles(text, secrets, vault_needles, body_cap);
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body
    };
    ContextPayload {
        text: tagged(kind, id, &safe_label, &body),
        label: safe_label,
    }
}

/// Ensures `requested_workspace_id` matches the session's bound SpanBay workspace.
fn require_bound_workspace(
    bound_workspace_id: Option<&str>,
    requested_workspace_id: &str,
) -> Result<(), AppError> {
    let bound = bound_workspace_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            AppError::validation(
                "Cannot mention a SpanBay workspace object: this chat is not bound to a SpanBay workspace.",
            )
        })?;
    if bound != requested_workspace_id.trim() {
        return Err(AppError::validation(
            "Cannot mention an object from a different SpanBay workspace than this chat's bound workspace.",
        ));
    }
    Ok(())
}

/// Returns the context kind string and optional backing object id for a [`ContextRef`].
fn ref_kind_and_id(reference: &ContextRef) -> (&'static str, Option<String>) {
    match reference {
        ContextRef::File { .. } => ("file", None),
        ContextRef::Folder { .. } => ("folder", None),
        ContextRef::Request { request_id, .. } => ("request", Some(request_id.trim().to_owned())),
        ContextRef::History { history_id, .. } => ("history", Some(history_id.trim().to_owned())),
        ContextRef::Environment { environment_id, .. } => {
            ("environment", Some(environment_id.trim().to_owned()))
        }
        ContextRef::Flow { flow_id, .. } => ("flow", Some(flow_id.trim().to_owned())),
        ContextRef::MockServer { mock_server_id, .. } => {
            ("mock_server", Some(mock_server_id.trim().to_owned()))
        }
        ContextRef::ChatSession { session_id } => {
            ("chat_session", Some(session_id.trim().to_owned()))
        }
        ContextRef::Gateway { .. } => ("gateway", None),
        ContextRef::Probe { .. } => ("probe", None),
        ContextRef::Assertion { .. } => ("assertion", None),
    }
}

/// Reads what `reference` names and renders its payload. Blocking (store or filesystem).
fn render_context(
    batch: &mut ContextBatch<'_>,
    store: &spanbay_store::DbConnection,
    reference: &ContextRef,
    usage: ContextUse,
    remaining_file_budget: &mut usize,
) -> Result<ContextPayload, AppError> {
    let bound_workspace_id = batch.bound_workspace_id;
    let vault_needles = batch.vault_needles;
    match reference {
        ContextRef::File {
            path,
            line_start,
            line_end,
        } => build_file(
            batch.workspace()?,
            path,
            *line_start,
            *line_end,
            vault_needles,
            remaining_file_budget,
        ),
        ContextRef::Folder { path } => build_folder(batch.workspace()?, path),
        ContextRef::Request {
            workspace_id,
            request_id,
        } => {
            require_bound_workspace(bound_workspace_id, workspace_id)?;
            let secrets = batch.workspace_secrets(store, workspace_id)?;
            let id = RequestId::new(request_id.trim())?;
            let workspace = WorkspaceId::new(workspace_id)?;
            let request = spanbay_store::workspace::get_request(store, &workspace, &id)?
                .ok_or_else(|| AppError::not_found(format!("No saved request {request_id}.")))?;
            Ok(render(
                reference,
                Some(&request),
                None,
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::History {
            workspace_id,
            history_id,
        } => {
            require_bound_workspace(bound_workspace_id, workspace_id)?;
            let secrets = batch.workspace_secrets(store, workspace_id)?;
            let id = HistoryEntryId::new(history_id.trim())?;
            let entry = spanbay_store::workspace::get_execution_history(store, workspace_id, &id)?
                .ok_or_else(|| AppError::not_found(format!("No history entry {history_id}.")))?;
            Ok(render(
                reference,
                None,
                Some(&entry),
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::Environment {
            workspace_id,
            environment_id,
        } => {
            require_bound_workspace(bound_workspace_id, workspace_id)?;
            let secrets = batch.workspace_secrets(store, workspace_id)?;
            let workspace = WorkspaceId::new(workspace_id)?;
            let id = EnvironmentId::new(environment_id.trim())?;
            let env = spanbay_store::workspace::get_environment(store, &workspace, &id)?
                .ok_or_else(|| AppError::not_found(format!("No environment {environment_id}.")))?;
            let label = format!("Environment: {}", env.name);
            let body = environment_text(&env);
            Ok(render_redacted(
                "environment",
                Some(id.as_str()),
                &label,
                &body,
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::Flow {
            workspace_id,
            flow_id,
        } => {
            require_bound_workspace(bound_workspace_id, workspace_id)?;
            let secrets = batch.workspace_secrets(store, workspace_id)?;
            let _workspace = WorkspaceId::new(workspace_id)?;
            let trimmed = flow_id.trim();
            if trimmed.is_empty() {
                return Err(AppError::validation("Flow id cannot be blank."));
            }
            let flow = spanbay_store::workspace::get_flow(store, trimmed)?
                .filter(|flow| flow.workspace_id.as_str() == workspace_id)
                .ok_or_else(|| AppError::not_found(format!("No flow {flow_id}.")))?;
            let label = format!("Flow: {}", flow.name);
            let body = flow_text(&flow);
            Ok(render_redacted(
                "flow",
                Some(trimmed),
                &label,
                &body,
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::MockServer {
            workspace_id,
            mock_server_id,
        } => {
            require_bound_workspace(bound_workspace_id, workspace_id)?;
            let secrets = batch.workspace_secrets(store, workspace_id)?;
            let _workspace = WorkspaceId::new(workspace_id)?;
            let trimmed = mock_server_id.trim();
            if trimmed.is_empty() {
                return Err(AppError::validation("Mock server id cannot be blank."));
            }
            let server = spanbay_store::workspace::get_mock_server(store, trimmed)?
                .filter(|server| server.workspace_id.as_str() == workspace_id)
                .ok_or_else(|| AppError::not_found(format!("No mock server {mock_server_id}.")))?;
            let label = format!("Mock server: {}", server.name);
            let body = mock_server_text(&server);
            Ok(render_redacted(
                "mock_server",
                Some(trimmed),
                &label,
                &body,
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::ChatSession { session_id } => {
            let trimmed = session_id.trim();
            if trimmed.is_empty() {
                return Err(AppError::validation("Chat session id cannot be blank."));
            }
            let session = agent::get_agent_session(store, trimmed)?
                .filter(|session| session.deleted_at_ms.is_none())
                .ok_or_else(|| AppError::not_found(format!("No chat session {session_id}.")))?;
            if let Some(ref_ws) = session.spanbay_workspace_id.as_deref() {
                require_bound_workspace(bound_workspace_id, ref_ws)?;
            }
            let (messages, has_older) =
                agent::list_messages_page(store, trimmed, None, CHAT_SESSION_RECENT_TURNS)?;
            let secrets = batch.all_secrets(store)?;
            let label = format!("Chat: {}", session.title);
            let body = chat_session_text(&session, &messages, has_older);
            Ok(render_redacted(
                "chat_session",
                Some(trimmed),
                &label,
                &body,
                secrets,
                vault_needles,
                usage,
            ))
        }
        ContextRef::Gateway { .. } | ContextRef::Probe { .. } | ContextRef::Assertion { .. } => {
            let secrets = batch.all_secrets(store)?;
            Ok(render(reference, None, None, secrets, vault_needles, usage))
        }
    }
}

enum PreparedContext<'a> {
    File {
        path: &'a str,
        line_start: Option<u32>,
        line_end: Option<u32>,
    },
    Folder(&'a str),
    Object(ContextPayload),
}

/// The text parts and structural [`MessageContextRef`] metadata of `references`, one per object,
/// in order. Blocking.
///
/// Enforces [`MAX_CONTEXTS_PER_MESSAGE`] and shares a [`MESSAGE_FILE_INLINE_BUDGET`] (256 KiB)
/// inline cap across workspace `File` mentions; files that do not fit degrade to path-only notes
/// without reading file bytes once exhausted.
///
/// # Errors
/// Exceeding [`MAX_CONTEXTS_PER_MESSAGE`] or any missing / disallowed / cross-workspace object
/// fails the whole message before anything is stored.
pub(super) fn context_parts(
    state: &AppState,
    workspace_dir: Option<&str>,
    bound_workspace_id: Option<&str>,
    references: &[ContextRef],
    usage: ContextUse,
) -> Result<(Vec<HubPart>, Vec<MessageContextRef>), AppError> {
    if references.len() > MAX_CONTEXTS_PER_MESSAGE {
        return Err(AppError::validation(format!(
            "A message can attach at most {MAX_CONTEXTS_PER_MESSAGE} context items (got {}).",
            references.len()
        )));
    }
    if references.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let vault_needles = match vault_redaction_needles(state) {
        Ok(needles) => needles,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.context",
                &format!(
                    "secret store unreadable, context attachments withheld: {}",
                    error.message()
                ),
            );
            return Err(AppError::internal(
                crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE,
            ));
        }
    };
    let mut batch = ContextBatch::new(state, workspace_dir, bound_workspace_id, &vault_needles);
    let mut remaining_file_budget = MESSAGE_FILE_INLINE_BUDGET;
    // Read object data and its named secrets under the same connection; filesystem work follows.
    let prepared = {
        let store = state.db().conn()?;
        let mut prepared = Vec::with_capacity(references.len());
        for reference in references {
            prepared.push(match reference {
                ContextRef::File {
                    path,
                    line_start,
                    line_end,
                } => PreparedContext::File {
                    path,
                    line_start: *line_start,
                    line_end: *line_end,
                },
                ContextRef::Folder { path } => PreparedContext::Folder(path),
                _ => PreparedContext::Object(render_context(
                    &mut batch,
                    &store,
                    reference,
                    usage,
                    &mut remaining_file_budget,
                )?),
            });
        }
        prepared
    };
    let mut parts = Vec::with_capacity(references.len());
    let mut metas = Vec::with_capacity(references.len());
    for (reference, prepared) in references.iter().zip(prepared) {
        let payload = match prepared {
            PreparedContext::File {
                path,
                line_start,
                line_end,
            } => build_file(
                batch.workspace()?,
                path,
                line_start,
                line_end,
                &vault_needles,
                &mut remaining_file_budget,
            )?,
            PreparedContext::Folder(path) => build_folder(batch.workspace()?, path)?,
            PreparedContext::Object(payload) => payload,
        };
        let (kind, id) = ref_kind_and_id(reference);
        metas.push(MessageContextRef {
            kind: kind.to_owned(),
            label: payload.label,
            id,
        });
        parts.push(HubPart::text(payload.text));
    }
    Ok((parts, metas))
}

#[cfg(test)]
mod tests;
