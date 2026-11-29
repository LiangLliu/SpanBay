//! Headless trigger parser, line-range parser, fuzzy ranker, path elision,
//! file disambiguation, and chip metadata codec for AI Chat composer `/` and `@`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use spanbay_core::agent::dto::ContextRef;
/// Inline text size threshold matching `context_payload::FILE_INLINE_MAX_BYTES` (100 KiB).
pub const FILE_INLINE_LIMIT_BYTES: u64 = 100 * 1024;

/// Which composer trigger character opened the autocomplete popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerKind {
    Slash,
    At,
}

impl TriggerKind {
    #[must_use]
    pub const fn as_char(self) -> char {
        match self {
            Self::Slash => '/',
            Self::At => '@',
        }
    }
}

/// Active trigger token directly preceding the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveTrigger {
    pub kind: TriggerKind,
    pub query: String,
    /// Byte range covering `{trigger}{query}` in the composer document.
    pub range: Range<usize>,
    /// Count of identical `{trigger}{query}` occurrences strictly before `range.start`.
    pub occurrence: usize,
}

/// Recorded `Esc` dismissal for one specific trigger token occurrence, keyed by start byte
/// offset and full token content so appending punctuation (`)`) or cursor moves preserve it
/// until the token text itself changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DismissedTrigger {
    pub kind: TriggerKind,
    pub start: usize,
    pub token_text: String,
}

impl DismissedTrigger {
    #[must_use]
    pub fn from_active(active: &ActiveTrigger) -> Self {
        Self {
            kind: active.kind,
            start: active.range.start,
            token_text: format!("{}{}", active.kind.as_char(), active.query),
        }
    }

    #[must_use]
    pub fn matches(&self, active: &ActiveTrigger) -> bool {
        self.kind == active.kind
            && self.start == active.range.start
            && self
                .token_text
                .strip_prefix(self.kind.as_char())
                .is_some_and(|q| q == active.query)
    }

    /// Returns `true` while the exact dismissed token is still intact at `self.start` in `text`.
    #[must_use]
    pub fn still_present_in(&self, text: &str) -> bool {
        if self.start > text.len() || !text.is_char_boundary(self.start) {
            return false;
        }
        let rest = &text[self.start..];
        let Some(after) = rest.strip_prefix(&self.token_text) else {
            return false;
        };
        after.chars().next().is_none_or(is_right_boundary_char)
    }
}

/// Built-in `/` local actions in prototype order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlashActionId {
    NewChat,
    Compact,
    PlanMode,
    OpenReview,
    Density,
    ClearQueue,
}

impl SlashActionId {
    pub const ALL: [Self; 6] = [
        Self::NewChat,
        Self::Compact,
        Self::PlanMode,
        Self::OpenReview,
        Self::Density,
        Self::ClearQueue,
    ];

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::NewChat => "new",
            Self::Compact => "compact",
            Self::PlanMode => "plan",
            Self::OpenReview => "open-review",
            Self::Density => "density",
            Self::ClearQueue => "clear-queue",
        }
    }
}

/// The 6 SpanBay object categories offered under `@`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpanBayObjectGroup {
    Requests,
    History,
    Environments,
    Flows,
    MockServers,
    Chats,
}

impl SpanBayObjectGroup {
    pub const ALL: [Self; 6] = [
        Self::Requests,
        Self::History,
        Self::Environments,
        Self::Flows,
        Self::MockServers,
        Self::Chats,
    ];
}

/// Structured metadata embedded in an `InlineToken`'s ID so undo/redo, draft persistence,
/// hover tooltips, and send-time `skills` / `ContextRef` extraction stay coherent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum ComposerChipMeta {
    Skill {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        description: String,
    },
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line_start: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line_end: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    Folder {
        path: String,
    },
    Request {
        workspace_id: String,
        request_id: String,
        method: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
    History {
        workspace_id: String,
        history_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
    Environment {
        workspace_id: String,
        environment_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
    Flow {
        workspace_id: String,
        flow_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
    MockServer {
        workspace_id: String,
        mock_server_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
    ChatSession {
        session_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        detail: String,
    },
}

/// Removes control characters and Unicode line separators forbidden by `InlineToken`.
#[must_use]
pub fn sanitize_token_field(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{FFFC}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.trim().to_owned()
}

impl ComposerChipMeta {
    #[must_use]
    pub fn to_token_id(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    #[must_use]
    pub fn from_token_id(id: &str) -> Option<Self> {
        serde_json::from_str(id).ok()
    }

    /// Formatted line range suffix without leading colon (`"10-20"`, `"10"`, `"10-"`).
    #[must_use]
    pub fn range_suffix(&self) -> Option<String> {
        let Self::File {
            line_start,
            line_end,
            ..
        } = self
        else {
            return None;
        };
        format_line_range(*line_start, *line_end)
    }

    /// Plain-text representation stored in the textarea buffer at the token's byte range.
    #[must_use]
    pub fn raw_text(&self) -> String {
        match self {
            Self::Skill { name, .. } => {
                let n = sanitize_token_field(name);
                if n.is_empty() {
                    "/skill".to_owned()
                } else {
                    format!("/{n}")
                }
            }
            Self::File {
                path,
                line_start,
                line_end,
                ..
            } => {
                let clean = sanitize_token_field(path);
                let p = if clean.is_empty() {
                    "file"
                } else {
                    clean.as_str()
                };
                match format_line_range(*line_start, *line_end) {
                    Some(r) => format!("@{p}:{r}"),
                    None => format!("@{p}"),
                }
            }
            Self::Folder { path } => {
                let clean = sanitize_token_field(path);
                let trimmed = clean.trim_end_matches('/');
                if trimmed.is_empty() {
                    "@folder/".to_owned()
                } else {
                    format!("@{trimmed}/")
                }
            }
            Self::Request { method, name, .. } => {
                let m = sanitize_token_field(method).to_ascii_uppercase();
                let n = sanitize_token_field(name);
                match (m.is_empty(), n.is_empty()) {
                    (false, false) => format!("@{m} {n}"),
                    (false, true) => format!("@{m}"),
                    (true, false) => format!("@{n}"),
                    (true, true) => "@request".to_owned(),
                }
            }
            Self::History { name, .. } => fallback_at_text(name, "history"),
            Self::Environment { name, .. } => fallback_at_text(name, "env"),
            Self::Flow { name, .. } => fallback_at_text(name, "flow"),
            Self::MockServer { name, .. } => fallback_at_text(name, "mock"),
            Self::ChatSession { name, .. } => fallback_at_text(name, "chat"),
        }
    }

    /// Default compact chip label (before same-name file disambiguation).
    #[must_use]
    pub fn base_label(&self) -> String {
        match self {
            Self::Skill { name, .. } => {
                let n = sanitize_token_field(name);
                if n.is_empty() {
                    "/skill".to_owned()
                } else {
                    format!("/{n}")
                }
            }
            Self::File { path, .. } => {
                let clean = sanitize_token_field(path);
                let base = split_file_path(&clean).0;
                if base.is_empty() {
                    "file".to_owned()
                } else {
                    base.to_owned()
                }
            }
            Self::Folder { path } => {
                let clean = sanitize_token_field(path);
                let trimmed = clean.trim_end_matches('/');
                if trimmed.is_empty() {
                    "folder/".to_owned()
                } else {
                    format!("{trimmed}/")
                }
            }
            Self::Request { method, name, .. } => {
                let n = sanitize_token_field(name);
                if !n.is_empty() {
                    return n;
                }
                let m = sanitize_token_field(method).to_ascii_uppercase();
                if m.is_empty() {
                    "request".to_owned()
                } else {
                    m
                }
            }
            Self::History { name, .. } => fallback_label(name, "history"),
            Self::Environment { name, .. } => fallback_label(name, "env"),
            Self::Flow { name, .. } => fallback_label(name, "flow"),
            Self::MockServer { name, .. } => fallback_label(name, "mock"),
            Self::ChatSession { name, .. } => fallback_label(name, "chat"),
        }
    }

    #[must_use]
    pub fn skill_name(&self) -> Option<&str> {
        match self {
            Self::Skill { name, .. } => Some(name.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn to_context_ref(&self) -> Option<ContextRef> {
        match self {
            Self::Skill { .. } => None,
            Self::File {
                path,
                line_start,
                line_end,
                ..
            } => Some(ContextRef::File {
                path: path.clone(),
                line_start: *line_start,
                line_end: *line_end,
            }),
            Self::Folder { path } => Some(ContextRef::Folder {
                path: path.trim_end_matches('/').to_owned(),
            }),
            Self::Request {
                workspace_id,
                request_id,
                ..
            } => Some(ContextRef::Request {
                workspace_id: workspace_id.clone(),
                request_id: request_id.clone(),
            }),
            Self::History {
                workspace_id,
                history_id,
                ..
            } => Some(ContextRef::History {
                workspace_id: workspace_id.clone(),
                history_id: history_id.clone(),
            }),
            Self::Environment {
                workspace_id,
                environment_id,
                ..
            } => Some(ContextRef::Environment {
                workspace_id: workspace_id.clone(),
                environment_id: environment_id.clone(),
            }),
            Self::Flow {
                workspace_id,
                flow_id,
                ..
            } => Some(ContextRef::Flow {
                workspace_id: workspace_id.clone(),
                flow_id: flow_id.clone(),
            }),
            Self::MockServer {
                workspace_id,
                mock_server_id,
                ..
            } => Some(ContextRef::MockServer {
                workspace_id: workspace_id.clone(),
                mock_server_id: mock_server_id.clone(),
            }),
            Self::ChatSession { session_id, .. } => Some(ContextRef::ChatSession {
                session_id: session_id.clone(),
            }),
        }
    }
}

/// Stable identity key for caching display metadata alongside a [`ContextRef`].
#[must_use]
pub fn context_ref_cache_key(ctx_ref: &ContextRef) -> Option<String> {
    match ctx_ref {
        ContextRef::File {
            path,
            line_start,
            line_end,
        } => Some(format!("file:{path}:{line_start:?}:{line_end:?}")),
        ContextRef::Folder { path } => Some(format!("folder:{path}")),
        ContextRef::Request {
            workspace_id,
            request_id,
        } => Some(format!("req:{workspace_id}:{request_id}")),
        ContextRef::History {
            workspace_id,
            history_id,
        } => Some(format!("hist:{workspace_id}:{history_id}")),
        ContextRef::Environment {
            workspace_id,
            environment_id,
        } => Some(format!("env:{workspace_id}:{environment_id}")),
        ContextRef::Flow {
            workspace_id,
            flow_id,
        } => Some(format!("flow:{workspace_id}:{flow_id}")),
        ContextRef::MockServer {
            workspace_id,
            mock_server_id,
        } => Some(format!("mock:{workspace_id}:{mock_server_id}")),
        ContextRef::ChatSession { session_id } => Some(format!("chat:{session_id}")),
        _ => None,
    }
}

/// Formats an optional 1-based line range without leading colon.
#[must_use]
pub fn format_line_range(line_start: Option<u32>, line_end: Option<u32>) -> Option<String> {
    match (line_start, line_end) {
        (None, None) => None,
        (Some(s), Some(e)) if s == e => Some(s.to_string()),
        (Some(s), Some(e)) => Some(format!("{s}-{e}")),
        (Some(s), None) => Some(format!("{s}-")),
        (None, Some(e)) => Some(format!("1-{e}")),
    }
}

/// Formats file byte size into KiB matching the prototype (`"14.2 KiB"`, `"209 KiB"`).
#[must_use]
pub fn format_kib(bytes: u64) -> String {
    let kib = bytes as f64 / 1024.0;
    if kib >= 100.0 {
        format!("{} KiB", kib.round() as u64)
    } else {
        format!("{kib:.1} KiB")
    }
}

fn fallback_at_text(name: &str, fallback: &str) -> String {
    let clean = sanitize_token_field(name);
    if clean.is_empty() {
        format!("@{fallback}")
    } else {
        format!("@{clean}")
    }
}

fn fallback_label(name: &str, fallback: &str) -> String {
    let clean = sanitize_token_field(name);
    if clean.is_empty() {
        fallback.to_owned()
    } else {
        clean
    }
}

fn is_opener_char(ch: char) -> bool {
    matches!(ch, '(' | '[' | '{' | '（' | '【' | '「' | '『')
}

fn matching_opener(closer: char) -> Option<char> {
    match closer {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        '）' => Some('（'),
        '】' => Some('【'),
        '」' => Some('「'),
        '』' => Some('『'),
        _ => None,
    }
}

/// Returns `true` when `ch` is a valid left boundary immediately before `/` or `@`
/// (whitespace or ASCII/full-width opening brackets).
#[must_use]
pub fn is_trigger_left_boundary(ch: char) -> bool {
    ch.is_whitespace() || is_opener_char(ch)
}

fn is_boundary_char(ch: char) -> bool {
    is_trigger_left_boundary(ch)
}

fn is_right_boundary_char(ch: char) -> bool {
    ch.is_whitespace()
        || matching_opener(ch).is_some()
        || matches!(
            ch,
            ',' | ';' | '!' | '?' | '，' | '。' | '、' | '；' | '！' | '？'
        )
}

/// Returns `true` if `query` contains a closing bracket with no matching opener inside `query`
/// (e.g. `(@foo)` or `/plan)` with caret after `)`). Balanced inner pairs like `file(1).rs`
/// and quoted `@"..."` payloads are allowed.
fn has_unmatched_closer(query: &str) -> bool {
    let to_scan = if let Some(after_open) = query.strip_prefix('"') {
        match after_open.find('"') {
            Some(close_ix) => &after_open[close_ix + 1..],
            None => return false,
        }
    } else {
        query
    };
    let mut stack: Vec<char> = Vec::new();
    for ch in to_scan.chars() {
        if is_opener_char(ch) {
            stack.push(ch);
        } else if let Some(expected) = matching_opener(ch) {
            if stack.last().copied() == Some(expected) {
                stack.pop();
            } else {
                return true;
            }
        }
    }
    false
}

/// Formats an `@` folder drill-in token, escaping spaces as `\ ` so the trigger stays active.
#[must_use]
pub fn format_at_drill_in_token(path: &str) -> String {
    let clean = sanitize_token_field(path);
    let trimmed = clean.trim_end_matches('/');
    let escaped = trimmed.replace(' ', "\\ ");
    format!("@{escaped}/")
}

/// Unescapes `\ ` and optional outer quotes from an `@` query fragment.
#[must_use]
pub fn unescape_at_query(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .map_or(trimmed, |s| s.strip_suffix('"').unwrap_or(s));
    unquoted.replace("\\ ", " ")
}

/// Parses an active `/` or `@` trigger immediately preceding `cursor_byte` in `text`.
///
/// Enforces approved boundaries:
/// - Trigger fires only at line start, after whitespace, after `(` `[` `{`, or immediately
///   after an existing inline atomic token (`token_ranges`).
/// - Token must end at caret: the char immediately after `cursor_byte` must be end-of-text,
///   whitespace, or closing punctuation (never mid-path `/usr|/local/bin` or mid-word `@rou|ter.rs`).
/// - Never fires when the trigger is directly followed by whitespace (`/ foo`, `@ bar`),
///   mid-word (`import "@scope/pkg"`, `user@example.com`, `path=/usr/bin`), inside URLs
///   (`https://...`), or for `/` queries containing a second `/` (`/usr/bin`).
/// - Safely validates and clamps `token_ranges` against UTF-8 char boundaries before slicing.
#[must_use]
pub fn parse_trigger_token(
    text: &str,
    cursor_byte: usize,
    token_ranges: &[Range<usize>],
) -> Option<ActiveTrigger> {
    parse_trigger_token_inner(text, cursor_byte, token_ranges, false)
}

/// Like [`parse_trigger_token`], but allows an empty trigger directly before whitespace
/// (used when the user explicitly clicks the `/ Skills` button before a space).
#[must_use]
pub fn parse_trigger_token_allowing_trailing_space(
    text: &str,
    cursor_byte: usize,
    token_ranges: &[Range<usize>],
) -> Option<ActiveTrigger> {
    parse_trigger_token_inner(text, cursor_byte, token_ranges, true)
}

fn parse_trigger_token_inner(
    text: &str,
    cursor_byte: usize,
    token_ranges: &[Range<usize>],
    allow_empty_before_space: bool,
) -> Option<ActiveTrigger> {
    if cursor_byte == 0 || cursor_byte > text.len() || !text.is_char_boundary(cursor_byte) {
        return None;
    }
    // Token must end at caret (never trigger inside `/usr|/local/bin` or `@rou|ter.rs`).
    if let Some(next_ch) = text[cursor_byte..].chars().next()
        && !is_right_boundary_char(next_ch)
    {
        return None;
    }

    // Validate and filter token_ranges against UTF-8 char boundaries before any slicing.
    let valid_ranges: Vec<Range<usize>> = token_ranges
        .iter()
        .filter(|r| {
            r.start < r.end
                && r.end <= text.len()
                && text.is_char_boundary(r.start)
                && text.is_char_boundary(r.end)
        })
        .cloned()
        .collect();
    // Caret strictly inside an existing atomic chip never triggers.
    if valid_ranges
        .iter()
        .any(|r| r.start < cursor_byte && cursor_byte < r.end)
    {
        return None;
    }
    let before = &text[..cursor_byte];

    // Stop backward scan at whitespace or the right edge of any inline chip before caret.
    let chip_floor = valid_ranges
        .iter()
        .filter(|r| r.end <= cursor_byte)
        .map(|r| r.end)
        .max()
        .unwrap_or(0);
    if chip_floor > before.len() || !before.is_char_boundary(chip_floor) {
        return None;
    }

    // Detect quoted `@"My Docs/..."` token before caret first.
    let slice_after_chip = &before[chip_floor..];
    let mut word_start = chip_floor;
    if let Some(quote_start) = find_active_quoted_at_start(slice_after_chip) {
        word_start = chip_floor + quote_start;
    } else {
        // Walk backward, treating `\ ` (escaped space) as part of the token for `@My\ Docs/`.
        let mut iter = slice_after_chip.char_indices().rev().peekable();
        while let Some((idx, ch)) = iter.next() {
            if ch.is_whitespace() {
                if ch == ' ' && iter.peek().is_some_and(|&(_, prev)| prev == '\\') {
                    iter.next();
                    continue;
                }
                word_start = chip_floor + idx + ch.len_utf8();
                break;
            }
        }
    }
    let word = &before[word_start..];
    if word.is_empty() {
        return None;
    }

    // Locate trigger char: either after leading opening brackets (`(@router`, `[/rev`, `（@foo`),
    // or right after an opening bracket inside a call expression (`check(@router`, `fn(@file(1).rs`).
    let mut trig_rel = 0usize;
    for (idx, ch) in word.char_indices() {
        if is_opener_char(ch) {
            trig_rel = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    let first_ch = word[trig_rel..].chars().next()?;
    let trig_offset = if matches!(first_ch, '/' | '@') {
        trig_rel
    } else {
        // Scan backward across all openers so inner `(` like `fn(@file(1).rs` does not mask `(@`.
        let mut found = None;
        for (idx, ch) in word.char_indices().rev() {
            if is_opener_char(ch) {
                let after = idx + ch.len_utf8();
                if matches!(word[after..].chars().next(), Some('/' | '@')) {
                    found = Some(after);
                    break;
                }
            }
        }
        found?
    };

    let trig_char = word[trig_offset..].chars().next()?;
    let kind = match trig_char {
        '/' => TriggerKind::Slash,
        '@' => TriggerKind::At,
        _ => return None,
    };

    let abs_start = word_start + trig_offset;
    let preceded_by_chip = valid_ranges.iter().any(|r| r.end == abs_start);
    if abs_start > 0 && !preceded_by_chip {
        let prev = before[..abs_start].chars().next_back()?;
        if !is_boundary_char(prev) {
            return None;
        }
    }

    let query = &word[trig_offset + trig_char.len_utf8()..];
    // Never fire right before a space when the trigger itself has no query (`/| foo`, `@| bar`),
    // unless explicitly requested by clicking the `/ Skills` button.
    if !allow_empty_before_space
        && query.is_empty()
        && text[cursor_byte..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    {
        return None;
    }

    // Reject `@@foo` / `@@` (`@` preceded by `@` must not trigger).
    if kind == TriggerKind::At && query.starts_with('@') {
        return None;
    }
    // Reject unmatched closing brackets inside the token (`(@foo)`, `/plan)` with caret after `)`).
    if has_unmatched_closer(query) {
        return None;
    }
    // Reject `/` containing another `/` (e.g. `/usr/bin` path) or any whitespace.
    if kind == TriggerKind::Slash && (query.contains('/') || query.chars().any(char::is_whitespace))
    {
        return None;
    }

    // Reject URL schemes (`http://`, `https://`).
    let prefix_before = &before[..abs_start];
    if prefix_before.ends_with(':') {
        let lower = prefix_before.to_ascii_lowercase();
        if lower.ends_with("http:") || lower.ends_with("https:") {
            return None;
        }
    }

    // Count prior occurrences of identical `{trigger}{query}` before `abs_start`.
    let full_tok = &before[abs_start..cursor_byte];
    let mut occurrence = 0usize;
    let mut scan = 0usize;
    while let Some(rel) = before[scan..abs_start].find(full_tok) {
        occurrence += 1;
        scan += rel + full_tok.len();
    }

    Some(ActiveTrigger {
        kind,
        query: query.to_owned(),
        range: abs_start..cursor_byte,
        occurrence,
    })
}

/// Detects an active `@"..."` quoted mention ending at the end of `s` (no newlines inside).
fn find_active_quoted_at_start(s: &str) -> Option<usize> {
    let at_q = s.rfind("@\"")?;
    let inside = &s[at_q + 2..];
    if inside.contains('\n') || inside.contains('\r') {
        return None;
    }
    // Allow either an unclosed quote (`@"My Docs/`) or a closing quote at the very end (`@"My Docs/"`).
    if let Some(close) = inside.find('"')
        && close + 1 != inside.len()
    {
        return None;
    }
    Some(at_q)
}

/// Result of splitting an `@` query into its search fragment, folder drill-in prefix,
/// and optional 1-based line range suffix (`@router.rs:10-20`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAtQuery {
    /// Query fragment with any valid trailing `:line` / `:start-end` removed (unescaped).
    pub search_query: String,
    /// When `search_query` ends with `/` or drills into a subfolder (`src/foo`), the folder prefix (`"src/"`).
    pub dir_prefix: Option<String>,
    pub line_start: Option<u32>,
    pub line_end: Option<u32>,
    pub range_display: Option<String>,
}

/// Parses an `@` trigger query into search text + optional line range (`:N` or `:N-M`, `1 <= N <= M`).
///
/// Hosts and IP:port patterns (e.g. `127.0.0.1:4020`, `localhost:8080`, `api.acme.dev:443`)
/// are never misinterpreted as line ranges, and a leading `/` (`@/refunds`) stays a query rather
/// than a root folder drill-in.
#[must_use]
pub fn parse_at_query(raw_query: &str) -> ParsedAtQuery {
    let unescaped = unescape_at_query(raw_query);
    let trimmed = unescaped.trim();
    let (base, line_start, line_end) = split_line_range_suffix(trimmed);
    let range_display = format_line_range(line_start, line_end);
    let dir_prefix = if base.starts_with('/') {
        None
    } else {
        base.rfind('/')
            .map(|slash| base[..=slash].to_owned())
            .filter(|p| !p.is_empty())
    };
    ParsedAtQuery {
        search_query: base.to_owned(),
        dir_prefix,
        line_start,
        line_end,
        range_display,
    }
}

fn looks_like_file_path_for_range(prefix: &str) -> bool {
    if prefix.is_empty() || prefix.contains("://") || prefix.starts_with('[') {
        return false;
    }
    // Exclude IPv4 addresses (`127.0.0.1`, `10.0.0.1`).
    if prefix.contains('.')
        && !prefix.contains('/')
        && prefix
            .split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    if prefix.contains('/') {
        return !prefix.starts_with("//") && !prefix.ends_with('/');
    }
    // Single filename without `/`: require a file extension and exclude common bare host TLDs.
    let Some((stem, ext)) = prefix.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty()
        || ext.is_empty()
        || ext.len() > 10
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
        || !ext.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return false;
    }
    let ext_lower = ext.to_ascii_lowercase();
    !matches!(
        ext_lower.as_str(),
        "com" | "net" | "org" | "dev" | "local" | "internal" | "localhost" | "lan" | "corp"
    )
}

fn parse_positive_u32(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = s.parse::<u32>().ok()?;
    (n >= 1).then_some(n)
}

fn split_line_range_suffix(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((prefix, suffix)) = raw.rsplit_once(':') else {
        return (raw, None, None);
    };
    if !looks_like_file_path_for_range(prefix) {
        return (raw, None, None);
    }
    if let Some((start_s, end_s)) = suffix.split_once('-') {
        let (Some(start), Some(end)) = (parse_positive_u32(start_s), parse_positive_u32(end_s))
        else {
            return (raw, None, None);
        };
        if start > end {
            return (raw, None, None);
        }
        return (prefix, Some(start), Some(end));
    }
    if let Some(line) = parse_positive_u32(suffix) {
        return (prefix, Some(line), Some(line));
    }
    (raw, None, None)
}
/// Splits a workspace-relative path into `(basename, parent_dir_without_trailing_slash)`.
#[must_use]
pub fn split_file_path(path: &str) -> (&str, &str) {
    let clean = path.trim_end_matches('/');
    match clean.rsplit_once('/') {
        Some((dir, name)) => (name, dir),
        None => (clean, ""),
    }
}

/// Elides middle directory segments on long parent paths while keeping the first and trailing
/// directories intact (matching `elideMiddleDir` in the prototype).
#[must_use]
pub fn elide_middle_dir(dir: &str, max_chars: usize) -> String {
    if dir.is_empty() || dir.chars().count() <= max_chars {
        return dir.to_owned();
    }
    let parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return dir.to_owned();
    }
    let first = parts[0];
    let last = parts[parts.len() - 1];
    if parts.len() > 3 {
        let two_tail = format!("{first}/…/{}/{last}", parts[parts.len() - 2]);
        if two_tail.chars().count() <= max_chars {
            return two_tail;
        }
    }
    format!("{first}/…/{last}")
}

/// Computes minimal disambiguating labels for file chips sharing the same basename.
///
/// Files with unique basenames keep just their basename (`router.rs`); distinct files sharing
/// a basename expand to the shortest trailing path suffix that distinguishes them (`a/mod.rs`,
/// `b/mod.rs`). Control characters are sanitized and empty labels fall back to the sanitized
/// full path (or `"file"`) so chips are never dropped.
#[must_use]
pub fn disambiguate_file_labels(files: &[(usize, &str)]) -> Vec<(usize, String)> {
    let sanitized: Vec<(usize, String)> = files
        .iter()
        .map(|&(idx, path)| (idx, sanitize_token_field(path)))
        .collect();

    let mut by_base: BTreeMap<String, Vec<(usize, &str)>> = BTreeMap::new();
    for (idx, clean_path) in &sanitized {
        let (base, _) = split_file_path(clean_path);
        by_base
            .entry(base.to_owned())
            .or_default()
            .push((*idx, clean_path.as_str()));
    }

    let mut labels: HashMap<usize, String> = HashMap::with_capacity(files.len());
    for (base, group) in by_base {
        let distinct_paths: Vec<&str> = {
            let mut seen: Vec<&str> = Vec::new();
            for &(_, p) in &group {
                if !seen.contains(&p) {
                    seen.push(p);
                }
            }
            seen
        };
        if distinct_paths.len() <= 1 {
            for (idx, path) in group {
                labels.insert(idx, non_empty_file_label(&base, path));
            }
            continue;
        }
        let segs_by_path: Vec<(&str, Vec<&str>)> = distinct_paths
            .iter()
            .map(|&p| (p, p.split('/').filter(|s| !s.is_empty()).collect()))
            .collect();
        for (idx, path) in group {
            let segs = segs_by_path
                .iter()
                .find(|(p, _)| *p == path)
                .map_or(&[][..], |(_, s)| s.as_slice());
            let mut take = 2usize.min(segs.len());
            while take < segs.len() {
                let candidate = segs[segs.len() - take..].join("/");
                let dup = segs_by_path.iter().any(|(other_p, other_segs)| {
                    *other_p != path
                        && other_segs.len() >= take
                        && other_segs[other_segs.len() - take..].join("/") == candidate
                });
                if !dup {
                    break;
                }
                take += 1;
            }
            let candidate = if segs.is_empty() {
                base.clone()
            } else {
                segs[segs.len() - take..].join("/")
            };
            labels.insert(idx, non_empty_file_label(&candidate, path));
        }
    }

    sanitized
        .iter()
        .map(|(idx, clean_path)| {
            let lbl = labels
                .remove(idx)
                .unwrap_or_else(|| non_empty_file_label(split_file_path(clean_path).0, clean_path));
            (*idx, lbl)
        })
        .collect()
}

fn non_empty_file_label(candidate: &str, full_clean_path: &str) -> String {
    let c = sanitize_token_field(candidate);
    if !c.is_empty() {
        return c;
    }
    if !full_clean_path.is_empty() {
        return full_clean_path.to_owned();
    }
    "file".to_owned()
}

/// Fuzzy match evaluation reusing [`fuzzy_score`] plus matched character indices and strength.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerMatch {
    pub score: i64,
    pub strong: bool,
    /// Matched char indices within `title` (0-based char positions, sorted ascending).
    pub title_indices: Vec<usize>,
}

fn is_word_sep(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '/' | '_' | '.' | ':' | '-')
}

/// Computes character-level highlight indices and whether a match in `text` is strong.
///
/// Maps Unicode case-folding expansions (such as `'İ'` -> `['i', '\u{0307}']`) back to original
/// character positions in `text` and prefers word-start matches over mid-word occurrences.
#[must_use]
pub fn match_text_indices(text: &str, query: &str) -> Option<(Vec<usize>, bool, i64)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some((Vec::new(), true, 0));
    }
    let text_chars: Vec<char> = text.chars().collect();
    let mut folded: Vec<char> = Vec::with_capacity(text_chars.len());
    let mut orig_idx: Vec<usize> = Vec::with_capacity(text_chars.len());
    for (ci, &ch) in text_chars.iter().enumerate() {
        for lc in ch.to_lowercase() {
            folded.push(lc);
            orig_idx.push(ci);
        }
    }
    let q_chars: Vec<char> = q.chars().collect();
    if q_chars.len() > folded.len() {
        return None;
    }

    let is_orig_word_start = |orig_i: usize| orig_i == 0 || is_word_sep(text_chars[orig_i - 1]);
    let is_folded_word_start = |fi: usize| {
        let oi = orig_idx[fi];
        (fi == 0 || orig_idx[fi - 1] != oi) && is_orig_word_start(oi)
    };

    // Contiguous substring search across all occurrences, preferring start-of-string > word-start > mid-word.
    let mut best_contig: Option<(u8, i64, usize)> = None;
    for start in 0..=folded.len() - q_chars.len() {
        if folded[start..start + q_chars.len()] == q_chars[..] {
            let first_orig = orig_idx[start];
            let (rank, base_bonus) = if first_orig == 0 && start == 0 {
                (2u8, 60i64)
            } else if is_folded_word_start(start) {
                (1u8, 35i64)
            } else {
                (0u8, 10i64)
            };
            let bonus = base_bonus - (first_orig as i64).min(30);
            if best_contig.is_none_or(|(br, bb, _)| (rank, bonus) > (br, bb)) {
                best_contig = Some((rank, bonus, start));
            }
        }
    }
    if let Some((_, bonus, start)) = best_contig {
        let mut indices = Vec::with_capacity(q_chars.len());
        for &oi in &orig_idx[start..start + q_chars.len()] {
            if indices.last().copied() != Some(oi) {
                indices.push(oi);
            }
        }
        return Some((indices, true, bonus));
    }

    // Ordered subsequence fallback: backward suffix reachability + forward word-start preference.
    let mut max_pos = vec![0usize; q_chars.len()];
    let mut qi = q_chars.len();
    for fi in (0..folded.len()).rev() {
        if qi > 0 && folded[fi] == q_chars[qi - 1] {
            qi -= 1;
            max_pos[qi] = fi;
            if qi == 0 {
                break;
            }
        }
    }
    if qi > 0 {
        return None;
    }

    let mut folded_picks = Vec::with_capacity(q_chars.len());
    let mut search_from = 0usize;
    for (step, &qch) in q_chars.iter().enumerate() {
        let limit = max_pos[step];
        let mut picked = None;
        let mut first_any = None;
        for (offset, &ch) in folded[search_from..=limit].iter().enumerate() {
            let fi = search_from + offset;
            if ch == qch {
                if first_any.is_none() {
                    first_any = Some(fi);
                }
                if is_folded_word_start(fi) {
                    picked = Some(fi);
                    break;
                }
            }
        }
        let chosen = picked.or(first_any)?;
        folded_picks.push(chosen);
        search_from = chosen + 1;
    }

    let mut indices = Vec::with_capacity(folded_picks.len());
    for fi in folded_picks {
        let oi = orig_idx[fi];
        if indices.last().copied() != Some(oi) {
            indices.push(oi);
        }
    }

    let mut consecutive = 0usize;
    let mut word_starts = 0usize;
    let mut total_gap = 0usize;
    for (i, &idx) in indices.iter().enumerate() {
        if is_orig_word_start(idx) {
            word_starts += 1;
        }
        if i > 0 {
            let gap = idx - indices[i - 1] - 1;
            total_gap += gap;
            if gap == 0 {
                consecutive += 1;
            }
        }
    }
    let q_len = indices.len().max(1);
    let strong = (word_starts >= q_len.min(2) && total_gap <= q_len * 4)
        || (q_len >= 2 && consecutive >= q_len - 1 && total_gap <= 2);
    let bonus = (word_starts as i64) * 18 + (consecutive as i64) * 12 - (total_gap as i64) * 4;
    Some((indices, strong, bonus))
}

/// Scores one candidate against `query`, evaluating `title` and `keywords` independently
/// (never matching across concatenated `title + keywords`).
///
/// Strong title matches strictly outrank weak description/secondary matches; when
/// `keyword_only_strong` is `false`, keyword/description-only hits stay weak (`strong = false`)
/// so weak-only results are never pre-highlighted.
#[must_use]
pub fn score_candidate(
    query: &str,
    title: &str,
    keywords: &str,
    keyword_only_strong: bool,
) -> Option<TriggerMatch> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(TriggerMatch {
            score: 100,
            strong: true,
            title_indices: Vec::new(),
        });
    }
    let title_match = score_title_field(title, &q);
    let kw_match = if keywords.trim().is_empty() {
        None
    } else if keyword_only_strong {
        score_strong_keyword_field(keywords, &q)
    } else {
        score_weak_description_field(keywords, &q)
    };
    match (title_match, kw_match) {
        (Some(t), Some(k)) => {
            if (t.strong, t.score) >= (k.strong, k.score) {
                Some(t)
            } else {
                Some(TriggerMatch {
                    score: k.score,
                    strong: k.strong,
                    title_indices: t.title_indices,
                })
            }
        }
        (Some(t), None) => Some(t),
        (None, Some(k)) => Some(k),
        (None, None) => None,
    }
}

fn score_title_field(title: &str, q_lower: &str) -> Option<TriggerMatch> {
    let (title_indices, strong, bonus) = match_text_indices(title, q_lower)?;
    let title_l = title.to_lowercase();
    let score = if title_l == q_lower {
        1_000
    } else if title_l.starts_with(q_lower) {
        880 + bonus
    } else if title_l.contains(q_lower) {
        let at_word = title_indices
            .first()
            .is_some_and(|&i| i == 0 || title.chars().nth(i - 1).is_some_and(is_word_sep));
        if at_word { 780 + bonus } else { 680 + bonus }
    } else if strong {
        500 + bonus
    } else {
        (180 + bonus.clamp(-80, 80)).min(260)
    };
    Some(TriggerMatch {
        score,
        strong,
        title_indices,
    })
}

fn score_strong_keyword_field(keywords: &str, q_lower: &str) -> Option<TriggerMatch> {
    // Score each unique whitespace-delimited token independently so repeated tokens never cause
    // `/oo`, `/pp`, or `/nn` false subsequence hits.
    let mut best: Option<(bool, i64)> = None;
    let mut seen: HashSet<&str> = HashSet::new();
    for token in keywords.split_whitespace() {
        if !seen.insert(token) {
            continue;
        }
        if let Some(m) = score_single_alias(token, q_lower) {
            best = match best {
                Some(prev) if prev >= m => Some(prev),
                _ => Some(m),
            };
        }
    }
    // Allow matching multi-word phrases (e.g. `POST /refunds`) only when the query itself
    // contains whitespace or `/` (never scattered single-word subsequences spanning distinct aliases).
    if q_lower.contains(char::is_whitespace) || q_lower.contains('/') {
        let kw_l = keywords.to_lowercase();
        if kw_l.contains(q_lower)
            && let Some((_, strong, bonus)) = match_text_indices(keywords, q_lower)
        {
            let cand = (
                strong,
                if kw_l.starts_with(q_lower) {
                    740 + bonus
                } else {
                    580 + bonus
                },
            );
            best = match best {
                Some(prev) if prev >= cand => Some(prev),
                _ => Some(cand),
            };
        }
    }
    best.map(|(strong, score)| TriggerMatch {
        score,
        strong,
        title_indices: Vec::new(),
    })
}

fn score_single_alias(token: &str, q_lower: &str) -> Option<(bool, i64)> {
    let (_, strong, bonus) = match_text_indices(token, q_lower)?;
    let tok_l = token.to_lowercase();
    let score = if tok_l == q_lower {
        980
    } else if tok_l.starts_with(q_lower) {
        740 + bonus
    } else if tok_l.contains(q_lower) {
        580 + bonus
    } else if strong {
        440 + bonus
    } else {
        (150 + bonus.clamp(-60, 60)).min(220)
    };
    Some((strong, score))
}
fn score_weak_description_field(desc: &str, q_lower: &str) -> Option<TriggerMatch> {
    let (_, is_contig_or_tight, bonus) = match_text_indices(desc, q_lower)?;
    // Description-only matches are always non-strong and strictly below strong title matches.
    let score = if is_contig_or_tight {
        (220 + bonus.clamp(-40, 40)).min(260)
    } else {
        (120 + bonus.clamp(-60, 60)).min(180)
    };
    Some(TriggerMatch {
        score,
        strong: false,
        title_indices: Vec::new(),
    })
}

/// Input describing one `/` action row for pure ranking.
#[derive(Debug, Clone)]
pub struct SlashActionInput {
    pub id: SlashActionId,
    pub name: String,
    pub description: String,
    pub aliases: String,
}

/// Input describing one enabled `/` skill row for pure ranking.
#[derive(Debug, Clone)]
pub struct SlashSkillInput {
    pub name: String,
    pub description: String,
}

/// Ranked `/` candidate item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCandidateKind {
    Action(SlashActionId),
    Skill { name: String, description: String },
}

/// One ranked `/` row ready for UI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedSlashRow {
    pub kind: SlashCandidateKind,
    pub display_name: String,
    pub secondary: String,
    pub highlight_indices: Vec<usize>,
    pub score: i64,
    pub strong: bool,
}

/// Grouped `/` ranking output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashGroupId {
    Actions,
    Skills,
}

/// One ranked group of `/` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedSlashGroup {
    pub id: SlashGroupId,
    pub best_score: i64,
    pub rows: Vec<RankedSlashRow>,
}

/// Ranks `/` Actions and Skills groups.
///
/// Empty query: fixed order (Actions first, then Skills).
/// Non-empty query: group containing the highest-scoring single match lifts to top.
#[must_use]
pub fn rank_slash_groups(
    query: &str,
    actions: &[SlashActionInput],
    skills: &[SlashSkillInput],
) -> Vec<RankedSlashGroup> {
    let q = query.trim();
    let mut act_rows = Vec::new();
    for a in actions {
        if q.is_empty() {
            act_rows.push(RankedSlashRow {
                kind: SlashCandidateKind::Action(a.id),
                display_name: a.name.clone(),
                secondary: a.description.clone(),
                highlight_indices: Vec::new(),
                score: 1_000,
                strong: true,
            });
            continue;
        }
        // Deduplicate slug + aliases so the English slug is never concatenated twice.
        let mut alias_tokens: Vec<&str> = Vec::new();
        let slug = a.id.slug();
        alias_tokens.push(slug);
        for tok in a.aliases.split_whitespace() {
            if !alias_tokens
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(tok))
            {
                alias_tokens.push(tok);
            }
        }
        let dedup_aliases = alias_tokens.join(" ");
        if let Some(m) = score_candidate(q, &a.name, &dedup_aliases, true) {
            act_rows.push(RankedSlashRow {
                kind: SlashCandidateKind::Action(a.id),
                display_name: a.name.clone(),
                secondary: a.description.clone(),
                highlight_indices: m.title_indices,
                score: m.score,
                strong: m.strong,
            });
        }
    }

    let mut skill_rows = Vec::new();
    for sk in skills {
        if q.is_empty() {
            skill_rows.push(RankedSlashRow {
                kind: SlashCandidateKind::Skill {
                    name: sk.name.clone(),
                    description: sk.description.clone(),
                },
                display_name: format!("/{}", sk.name),
                secondary: sk.description.clone(),
                highlight_indices: Vec::new(),
                score: 900,
                strong: true,
            });
            continue;
        }
        if let Some(m) = score_candidate(q, &sk.name, &sk.description, false) {
            // Shift char indices by +1 for the leading `/` in display_name.
            let indices = m.title_indices.into_iter().map(|i| i + 1).collect();
            // Slight tie-break boost for direct skill-name matches (matching prototype `/rev`).
            let score = if m.strong { m.score + 5 } else { m.score };
            skill_rows.push(RankedSlashRow {
                kind: SlashCandidateKind::Skill {
                    name: sk.name.clone(),
                    description: sk.description.clone(),
                },
                display_name: format!("/{}", sk.name),
                secondary: sk.description.clone(),
                highlight_indices: indices,
                score,
                strong: m.strong,
            });
        }
    }

    if !q.is_empty() {
        act_rows.sort_by(|a, b| b.strong.cmp(&a.strong).then_with(|| b.score.cmp(&a.score)));
        skill_rows.sort_by(|a, b| b.strong.cmp(&a.strong).then_with(|| b.score.cmp(&a.score)));
    }

    let mut groups = Vec::new();
    if let Some(first) = act_rows.first() {
        groups.push(RankedSlashGroup {
            id: SlashGroupId::Actions,
            best_score: first.score,
            rows: act_rows,
        });
    }
    if let Some(first) = skill_rows.first() {
        groups.push(RankedSlashGroup {
            id: SlashGroupId::Skills,
            best_score: first.score,
            rows: skill_rows,
        });
    }
    if !q.is_empty() && groups.len() > 1 {
        groups.sort_by(|a, b| {
            let a_strong = a.rows.first().is_some_and(|r| r.strong);
            let b_strong = b.rows.first().is_some_and(|r| r.strong);
            b_strong
                .cmp(&a_strong)
                .then_with(|| b.best_score.cmp(&a.best_score))
        });
    }
    groups
}

/// Computes initial highlighted row index: `None` when empty or when only weak/stale rows exist;
/// otherwise selects the first strong/fresh row.
#[must_use]
pub fn initial_active_index(_query: &str, strong_flags: &[bool]) -> Option<usize> {
    strong_flags.iter().position(|&s| s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_boundary_accepts_valid_positions_and_rejects_false_positives() {
        // Valid positions: line start, after space, after newline, after opening brackets, after chip.
        let t = parse_trigger_token("/", 1, &[]).expect("line start slash");
        assert_eq!(t.kind, TriggerKind::Slash);
        assert_eq!(t.query, "");
        assert_eq!(t.range, 0..1);

        let t = parse_trigger_token("check @router", 13, &[]).expect("after space");
        assert_eq!(t.kind, TriggerKind::At);
        assert_eq!(t.query, "router");
        assert_eq!(t.range, 6..13);

        let t = parse_trigger_token("line1\n/plan", 11, &[]).expect("after newline");
        assert_eq!(t.kind, TriggerKind::Slash);
        assert_eq!(t.query, "plan");
        assert_eq!(t.range, 6..11);

        for (input, expected_q, expected_start) in [
            ("(@router.rs", "router.rs", 1),
            ("[/rev", "rev", 1),
            ("{@env", "env", 1),
            ("fn(@src/lib.rs", "src/lib.rs", 3),
        ] {
            let tok = parse_trigger_token(input, input.len(), &[])
                .unwrap_or_else(|| panic!("expected trigger in {input:?}"));
            assert_eq!(tok.query, expected_q);
            assert_eq!(tok.range.start, expected_start);
        }

        // Immediately following an inline atomic chip without whitespace.
        let chip_text = "/rust-review@router";
        let chip_range = 0..12;
        let tok = parse_trigger_token(
            chip_text,
            chip_text.len(),
            std::slice::from_ref(&chip_range),
        )
        .expect("after chip");
        assert_eq!(tok.kind, TriggerKind::At);
        assert_eq!(tok.query, "router");
        assert_eq!(tok.range, 12..19);

        // Rejections: space after trigger, mid-word, URLs, paths with second `/`.
        for bad in [
            "/ ",
            "@ ",
            "/ foo",
            "@ bar",
            "import \"@scope/pkg\"",
            "user@example.com",
            "path=/usr/bin",
            "https://example.com",
            "http://localhost:8080",
            "/usr/bin",
            "foo/bar",
        ] {
            assert!(
                parse_trigger_token(bad, bad.len(), &[]).is_none(),
                "must not trigger for {bad:?}"
            );
        }

        // Trigger right before a space (caret between `/` and ` `) must not trigger.
        assert!(parse_trigger_token("/ foo", 1, &[]).is_none());
        assert!(parse_trigger_token("@ bar", 1, &[]).is_none());
    }

    #[test]
    fn tracks_occurrence_index_for_esc_dismissal() {
        let text = "/rev and /rev";
        let second = parse_trigger_token(text, text.len(), &[]).expect("second /rev");
        assert_eq!(second.occurrence, 1);
        let dismissed = DismissedTrigger::from_active(&second);
        assert!(dismissed.matches(&second));

        let edited = "/rev and /revi";
        let after_edit = parse_trigger_token(edited, edited.len(), &[]).expect("edited");
        assert!(!dismissed.matches(&after_edit));
    }

    #[test]
    fn parses_at_query_line_ranges_and_rejects_invalid_ranges() {
        let q = parse_at_query("src/router.rs:10-20");
        assert_eq!(q.search_query, "src/router.rs");
        assert_eq!(q.dir_prefix.as_deref(), Some("src/"));
        assert_eq!(q.line_start, Some(10));
        assert_eq!(q.line_end, Some(20));
        assert_eq!(q.range_display.as_deref(), Some("10-20"));

        let single = parse_at_query("router.rs:42");
        assert_eq!(single.search_query, "router.rs");
        assert_eq!(single.line_start, Some(42));
        assert_eq!(single.line_end, Some(42));
        assert_eq!(single.range_display.as_deref(), Some("42"));

        // Invalid: trailing colon, open-ended range, 0-based, reversed, leading `+`, non-numeric, empty path.
        for raw in [
            "router.rs:",
            "router.rs:10-",
            "router.rs:0",
            "router.rs:20-10",
            "router.rs:+10",
            "router.rs:+10-20",
            "router.rs:10-+20",
            "router.rs:abc",
            ":10-20",
        ] {
            let bad = parse_at_query(raw);
            assert_eq!(bad.line_start, None, "must ignore invalid range in {raw}");
            assert_eq!(bad.line_end, None, "must ignore invalid range in {raw}");
            assert_eq!(bad.search_query, raw);
        }
    }

    #[test]
    fn ranks_slash_groups_fixed_when_empty_and_lifts_best_group_on_query() {
        let actions = vec![
            SlashActionInput {
                id: SlashActionId::NewChat,
                name: "New chat".into(),
                description: "Start fresh".into(),
                aliases: "new clear".into(),
            },
            SlashActionInput {
                id: SlashActionId::OpenReview,
                name: "Open review".into(),
                description: "Toggle diff panel".into(),
                aliases: "open-review review diff".into(),
            },
        ];
        let skills = vec![
            SlashSkillInput {
                name: "rust-review".into(),
                description: "Rust checklist".into(),
            },
            SlashSkillInput {
                name: "i18n-sync".into(),
                description: "Locale sync".into(),
            },
        ];

        // Empty query keeps Actions above Skills.
        let empty = rank_slash_groups("", &actions, &skills);
        assert_eq!(empty.len(), 2);
        assert_eq!(empty[0].id, SlashGroupId::Actions);
        assert_eq!(empty[1].id, SlashGroupId::Skills);

        // Query `/rev` lifts Skills group (`rust-review`) above Actions (`Open review`).
        let rev = rank_slash_groups("rev", &actions, &skills);
        assert_eq!(rev.len(), 2);
        assert_eq!(rev[0].id, SlashGroupId::Skills);
        assert_eq!(rev[0].rows[0].display_name, "/rust-review");
        assert_eq!(rev[0].rows[0].highlight_indices, vec![6, 7, 8]);
        assert!(rev[0].rows[0].strong);

        // Weak-only scattered subsequence produces no pre-highlight.
        let weak = rank_slash_groups("rtk", &actions, &skills);
        let flags: Vec<bool> = weak
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.strong))
            .collect();
        assert_eq!(initial_active_index("rtk", &flags), None);
    }

    #[test]
    fn elides_middle_dirs_and_disambiguates_same_name_files() {
        assert_eq!(
            elide_middle_dir("crates/spanbay-app-agent/src/agent_service", 34),
            "crates/…/src/agent_service"
        );
        assert_eq!(elide_middle_dir("src/llm", 34), "src/llm");

        let labels = disambiguate_file_labels(&[
            (0, "crates/spanbay-store/src/storage/a/mod.rs"),
            (1, "crates/spanbay-store/src/storage/b/mod.rs"),
            (2, "crates/spanbay-core/src/llm/router.rs"),
        ]);
        assert_eq!(
            labels,
            vec![
                (0, "a/mod.rs".into()),
                (1, "b/mod.rs".into()),
                (2, "router.rs".into()),
            ]
        );
    }

    #[test]
    fn parse_trigger_token_validates_misaligned_utf8_and_out_of_bounds_token_ranges() {
        // CJK chars are 3 bytes each; pass mid-char and out-of-bounds token ranges.
        let text = "中文测试 @router.rs";
        let bad_ranges = vec![1..2, 2..5, 0..999, 100..200];
        let tok = parse_trigger_token(text, text.len(), &bad_ranges).expect("valid @ after CJK");
        assert_eq!(tok.kind, TriggerKind::At);
        assert_eq!(tok.query, "router.rs");
        // Mid-char cursor_byte returns None without panicking.
        assert!(parse_trigger_token(text, 1, &bad_ranges).is_none());
    }

    #[test]
    fn trigger_right_boundary_esc_dismiss_survival_and_escaped_space_dirs() {
        // Caret mid-path or mid-word must not open.
        assert!(parse_trigger_token("/usr/local/bin", 4, &[]).is_none());
        assert!(parse_trigger_token("@router.rs", 4, &[]).is_none());
        assert!(parse_trigger_token("@router.rs", 7, &[]).is_none());
        // Closing punctuation right after caret IS a valid end boundary.
        let tok = parse_trigger_token("(@router.rs)", 11, &[]).expect("before )");
        assert_eq!(tok.query, "router.rs");

        // Esc-dismiss survives appending `)` and moving left by one, clears only when token edits.
        let active = parse_trigger_token("/plan", 5, &[]).expect("/plan");
        let dismissed = DismissedTrigger::from_active(&active);
        assert!(dismissed.still_present_in("/plan)"));
        let after_paren_left = parse_trigger_token("/plan)", 5, &[]).expect("/plan before )");
        assert!(dismissed.matches(&after_paren_left));
        assert!(parse_trigger_token("/plan)", 4, &[]).is_none());
        assert!(!dismissed.still_present_in("/pla)"));

        // Dir names with spaces round-trip via escaped `\ ` and quoted `@"..."`.
        let drill = format_at_drill_in_token("My Docs");
        assert_eq!(drill, "@My\\ Docs/");
        let active_dir = parse_trigger_token(&drill, drill.len(), &[]).expect("escaped dir");
        assert_eq!(active_dir.kind, TriggerKind::At);
        let parsed = parse_at_query(&active_dir.query);
        assert_eq!(parsed.search_query, "My Docs/");
        assert_eq!(parsed.dir_prefix.as_deref(), Some("My Docs/"));

        let with_file = "@My\\ Docs/notes.md:10-20";
        let active_file =
            parse_trigger_token(with_file, with_file.len(), &[]).expect("escaped file");
        let parsed_file = parse_at_query(&active_file.query);
        assert_eq!(parsed_file.search_query, "My Docs/notes.md");
        assert_eq!(parsed_file.line_start, Some(10));
        assert_eq!(parsed_file.line_end, Some(20));

        let quoted = "@\"My Docs/\"";
        let active_quoted = parse_trigger_token(quoted, quoted.len(), &[]).expect("quoted dir");
        assert_eq!(
            parse_at_query(&active_quoted.query).search_query,
            "My Docs/"
        );
    }

    #[test]
    fn ranking_strong_title_beats_weak_desc_zh_new_ranks_first_no_double_slug_or_cross_field() {
        let zh_actions = vec![
            SlashActionInput {
                id: SlashActionId::NewChat,
                name: "新建对话".into(),
                description: "开启空白对话并保留当前绑定".into(),
                aliases: "new clear xinjian 新建".into(),
            },
            SlashActionInput {
                id: SlashActionId::PlanMode,
                name: "计划".into(),
                description: "仅分析与规划方案".into(),
                aliases: "plan jihua 计划".into(),
            },
            SlashActionInput {
                id: SlashActionId::OpenReview,
                name: "打开审查".into(),
                description: "开关右侧代码改动审查面板".into(),
                aliases: "open-review review diff shencha 审查".into(),
            },
        ];
        let skills = vec![
            SlashSkillInput {
                name: "new-endpoint".into(),
                description: "Scaffold a new endpoint".into(),
            },
            SlashSkillInput {
                name: "unrelated".into(),
                description: "Mentions new and alpha beta in description".into(),
            },
        ];

        // `/new` in zh must rank 新建对话 first via exact English command slug.
        let new_hits = rank_slash_groups("new", &zh_actions, &skills);
        assert_eq!(new_hits[0].id, SlashGroupId::Actions);
        assert_eq!(
            new_hits[0].rows[0].kind,
            SlashCandidateKind::Action(SlashActionId::NewChat)
        );
        assert!(new_hits[0].rows[0].strong);

        // Slug must not be concatenated twice: `/oo`, `/pp` must not hit `open-review`/`plan`,
        // and `/nn` must not hit `NewChat` when aliases do not themselves contain two `n`s.
        for bogus in ["oo", "pp"] {
            let hits = rank_slash_groups(bogus, &zh_actions, &[]);
            assert!(
                hits.is_empty(),
                "/{bogus} must not falsely match duplicated slug/aliases: {hits:?}"
            );
        }
        let en_new = vec![SlashActionInput {
            id: SlashActionId::NewChat,
            name: "New chat".into(),
            description: "Start fresh".into(),
            aliases: "new clear".into(),
        }];
        assert!(
            rank_slash_groups("nn", &en_new, &[]).is_empty(),
            "/nn must not falsely match duplicated `new` slug"
        );

        // Strong title beats weak description, and weak-only description is not pre-highlighted.
        let strong_title = score_candidate("alpha", "alpha-tool", "", false).expect("title hit");
        let desc_only = score_candidate("alpha", "other", "uses alpha in description", false)
            .expect("desc hit");
        assert!(strong_title.strong);
        assert!(!desc_only.strong);
        assert!(strong_title.score > desc_only.score);
        assert_eq!(initial_active_index("alpha", &[desc_only.strong]), None);

        // No cross-field fuzzy matches spanning title + keywords.
        assert!(score_candidate("ab", "alpha", "beta", true).is_none());
        assert!(crate::state::palette::fuzzy_score("ab", "alpha", "beta").is_none());
    }

    #[test]
    fn disambiguate_file_labels_never_drops_control_chars_or_empty_paths() {
        let labels = disambiguate_file_labels(&[
            (0, "a/\tmod.rs"),
            (1, "b/\nmod.rs"),
            (2, ""),
            (3, "/"),
            (4, "\u{2028}\t"),
        ]);
        assert_eq!(labels.len(), 5);
        for (idx, lbl) in &labels {
            assert!(!lbl.is_empty(), "chip {idx} label must never be empty");
            assert!(
                !lbl.chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
                "chip {idx} label {lbl:?} must not contain control chars"
            );
        }
    }

    #[test]
    fn parse_at_query_excludes_hosts_and_ip_ports_from_line_ranges() {
        for host in [
            "127.0.0.1:4020",
            "10.0.0.1:8080",
            "localhost:3000",
            "api.acme.dev:443",
            "[::1]:8080",
            "http://127.0.0.1:4020",
        ] {
            let parsed = parse_at_query(host);
            assert_eq!(
                parsed.line_start, None,
                "{host} must not parse as line range"
            );
            assert_eq!(parsed.line_end, None, "{host} must not parse as line range");
            assert_eq!(parsed.search_query, host);
        }
    }

    #[test]
    fn trigger_boundaries_table_driven_brackets_double_at_fullwidth_and_esc_survival() {
        type BoundaryCase<'a> = (&'a str, usize, Option<(TriggerKind, &'a str, usize)>);
        let cases: &[BoundaryCase<'_>] = &[
            // Esc + typing `)` leaves caret after `)` -> must NOT trigger.
            ("/plan)", 6, None),
            ("(/plan)", 7, None),
            // `(@foo)` with caret after `)` -> must NOT trigger; before `)` -> triggers.
            ("(@foo)", 6, None),
            ("(@foo)", 5, Some((TriggerKind::At, "foo", 1))),
            ("[@foo]", 6, None),
            ("{@foo}", 6, None),
            // `@@foo` and `@@` -> `@` preceded by `@` must NOT trigger.
            ("@@foo", 5, None),
            ("@@", 2, None),
            ("(@@foo", 6, None),
            ("check @@foo", 11, None),
            // `(` inside the token after the trigger start (`fn(@file(1).rs`).
            (
                "fn(@file(1).rs",
                14,
                Some((TriggerKind::At, "file(1).rs", 3)),
            ),
            (
                "fn(@file(1).rs)",
                14,
                Some((TriggerKind::At, "file(1).rs", 3)),
            ),
            ("fn(@file(1).rs)", 15, None),
            ("fn(@file(1", 10, Some((TriggerKind::At, "file(1", 3))),
            // Full-width openers `（【「『` and matching closers.
            (
                "（@foo",
                "（@foo".len(),
                Some((TriggerKind::At, "foo", "（".len())),
            ),
            (
                "【@foo",
                "【@foo".len(),
                Some((TriggerKind::At, "foo", "【".len())),
            ),
            (
                "「/plan",
                "「/plan".len(),
                Some((TriggerKind::Slash, "plan", "「".len())),
            ),
            (
                "『@src/a.rs",
                "『@src/a.rs".len(),
                Some((TriggerKind::At, "src/a.rs", "『".len())),
            ),
            (
                "看（@foo",
                "看（@foo".len(),
                Some((TriggerKind::At, "foo", "看（".len())),
            ),
            ("（@foo）", "（@foo）".len(), None),
            (
                "（@foo）",
                "（@foo".len(),
                Some((TriggerKind::At, "foo", "（".len())),
            ),
            ("『@foo』", "『@foo』".len(), None),
            (
                "『@foo』",
                "『@foo".len(),
                Some((TriggerKind::At, "foo", "『".len())),
            ),
        ];
        for &(input, cursor, expected) in cases {
            let got = parse_trigger_token(input, cursor, &[]);
            match expected {
                None => assert!(
                    got.is_none(),
                    "expected None for ({input:?}, cursor={cursor}), got {got:?}"
                ),
                Some((kind, query, start)) => {
                    let tok = got.unwrap_or_else(|| {
                        panic!("expected Some for ({input:?}, cursor={cursor}), got None")
                    });
                    assert_eq!(tok.kind, kind, "kind mismatch for {input:?}");
                    assert_eq!(tok.query, query, "query mismatch for {input:?}");
                    assert_eq!(tok.range.start, start, "start mismatch for {input:?}");
                }
            }
        }

        // `/plan` + Esc + typing `)` must keep dismissal intact and never reopen popup.
        let active = parse_trigger_token("/plan", 5, &[]).expect("/plan");
        let dismissed = DismissedTrigger::from_active(&active);
        assert!(dismissed.still_present_in("/plan)"));
        assert!(parse_trigger_token("/plan)", 6, &[]).is_none());
        let back_left = parse_trigger_token("/plan)", 5, &[]).expect("before )");
        assert!(dismissed.matches(&back_left));
    }

    #[test]
    fn at_query_leading_slash_unicode_case_fold_word_start_and_empty_chip_raw_text() {
        // Leading `/` after `@` is a query, never a root `dir_prefix`.
        for q in ["/refunds", "/v1/refunds", "/"] {
            let parsed = parse_at_query(q);
            assert_eq!(parsed.dir_prefix, None, "@{q} must not set dir_prefix");
            assert_eq!(parsed.search_query, q);
        }
        assert_eq!(
            parse_at_query("src/refunds").dir_prefix.as_deref(),
            Some("src/")
        );

        // Turkish capital dotted I (`İ`, U+0130) self-match and index mapping.
        let (idx_self, strong_self, _) = match_text_indices("İ", "İ").expect("İ must self-match");
        assert_eq!(idx_self, vec![0]);
        assert!(strong_self);
        let (idx_ist, _, _) = match_text_indices("İstanbul", "İs").expect("İstanbul must match İs");
        assert_eq!(idx_ist, vec![0, 1]);
        let (idx_tan, _, _) =
            match_text_indices("İstanbul", "tan").expect("İstanbul must match tan");
        assert_eq!(idx_tan, vec![2, 3, 4]);

        // Prefer word-start matches over earlier mid-word matches (contiguous and subsequence).
        let (contig_idx, _, _) =
            match_text_indices("foobar_bar", "bar").expect("contiguous word-start");
        assert_eq!(contig_idx, vec![7, 8, 9]);
        let (sub_idx, _, _) =
            match_text_indices("af_foo_bar", "fb").expect("subsequence word-start");
        assert_eq!(sub_idx, vec![3, 7]);

        // Empty Skill / Request / File / Folder edge cases produce sane, non-empty, trimmed text.
        let empty_skill = ComposerChipMeta::Skill {
            name: " \t ".into(),
            description: String::new(),
        };
        assert_eq!(empty_skill.raw_text(), "/skill");
        assert_eq!(empty_skill.base_label(), "/skill");

        let empty_req_with_method = ComposerChipMeta::Request {
            workspace_id: "w".into(),
            request_id: "r".into(),
            method: "post".into(),
            name: "  ".into(),
            detail: String::new(),
        };
        assert_eq!(empty_req_with_method.raw_text(), "@POST");
        assert_eq!(empty_req_with_method.base_label(), "POST");

        let empty_req_all = ComposerChipMeta::Request {
            workspace_id: "w".into(),
            request_id: "r".into(),
            method: "".into(),
            name: "\n".into(),
            detail: String::new(),
        };
        assert_eq!(empty_req_all.raw_text(), "@request");
        assert_eq!(empty_req_all.base_label(), "request");

        let empty_file_range = ComposerChipMeta::File {
            path: " ".into(),
            line_start: Some(10),
            line_end: Some(20),
            bytes: None,
        };
        assert_eq!(empty_file_range.raw_text(), "@file:10-20");
        assert_eq!(empty_file_range.base_label(), "file");

        let empty_folder = ComposerChipMeta::Folder { path: "///".into() };
        assert_eq!(empty_folder.raw_text(), "@folder/");
        assert_eq!(empty_folder.base_label(), "folder/");
    }
}
