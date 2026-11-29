//! Headless trigger parser, line-range parser, fuzzy ranker, path elision,
//! file disambiguation, and chip metadata codec for AI Chat composer `/` and `@`.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use spanbay_core::agent::dto::ContextRef;

use super::palette::fuzzy_score;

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

/// Recorded `Esc` dismissal for one specific trigger token occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DismissedTrigger {
    pub kind: TriggerKind,
    pub query: String,
    pub occurrence: usize,
}

impl DismissedTrigger {
    #[must_use]
    pub fn from_active(active: &ActiveTrigger) -> Self {
        Self {
            kind: active.kind,
            query: active.query.clone(),
            occurrence: active.occurrence,
        }
    }

    #[must_use]
    pub fn matches(&self, active: &ActiveTrigger) -> bool {
        self.kind == active.kind
            && self.query == active.query
            && self.occurrence == active.occurrence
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
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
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
        let raw = match self {
            Self::Skill { name, .. } => format!("/{}", sanitize_token_field(name)),
            Self::File {
                path,
                line_start,
                line_end,
                ..
            } => {
                let p = sanitize_token_field(path);
                match format_line_range(*line_start, *line_end) {
                    Some(r) => format!("@{p}:{r}"),
                    None => format!("@{p}"),
                }
            }
            Self::Folder { path } => {
                let clean = sanitize_token_field(path);
                let trimmed = clean.trim_end_matches('/');
                format!("@{trimmed}/")
            }
            Self::Request { method, name, .. } => {
                let m = sanitize_token_field(method).to_ascii_uppercase();
                let n = sanitize_token_field(name);
                if m.is_empty() {
                    format!("@{n}")
                } else {
                    format!("@{m} {n}")
                }
            }
            Self::History { name, .. }
            | Self::Environment { name, .. }
            | Self::Flow { name, .. }
            | Self::MockServer { name, .. }
            | Self::ChatSession { name, .. } => format!("@{}", sanitize_token_field(name)),
        };
        if raw.len() <= 1 {
            "@ref".to_owned()
        } else {
            raw
        }
    }

    /// Default compact chip label (before same-name file disambiguation).
    #[must_use]
    pub fn base_label(&self) -> String {
        let label = match self {
            Self::Skill { name, .. } => format!("/{}", sanitize_token_field(name)),
            Self::File { path, .. } => split_file_path(&sanitize_token_field(path)).0.to_owned(),
            Self::Folder { path } => {
                let clean = sanitize_token_field(path);
                format!("{}/", clean.trim_end_matches('/'))
            }
            Self::Request { name, .. }
            | Self::History { name, .. }
            | Self::Environment { name, .. }
            | Self::Flow { name, .. }
            | Self::MockServer { name, .. }
            | Self::ChatSession { name, .. } => sanitize_token_field(name),
        };
        if label.is_empty() {
            "ref".to_owned()
        } else {
            label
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

fn is_boundary_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '(' | '[' | '{')
}

/// Parses an active `/` or `@` trigger immediately preceding `cursor_byte` in `text`.
///
/// Enforces approved boundaries:
/// - Trigger fires only at line start, after whitespace, after `(` `[` `{`, or immediately
///   after an existing inline atomic token (`token_ranges`).
/// - Never fires when the trigger is directly followed by whitespace (`/ foo`, `@ bar`),
///   mid-word (`import "@scope/pkg"`, `user@example.com`, `path=/usr/bin`), inside URLs
///   (`https://...`), or for `/` queries containing a second `/` (`/usr/bin`).
#[must_use]
pub fn parse_trigger_token(
    text: &str,
    cursor_byte: usize,
    token_ranges: &[Range<usize>],
) -> Option<ActiveTrigger> {
    if cursor_byte == 0 || cursor_byte > text.len() || !text.is_char_boundary(cursor_byte) {
        return None;
    }
    // Caret strictly inside an existing atomic chip never triggers.
    if token_ranges
        .iter()
        .any(|r| r.start < cursor_byte && cursor_byte < r.end)
    {
        return None;
    }
    let before = &text[..cursor_byte];

    // Stop backward scan at whitespace or the right edge of any inline chip before caret.
    let chip_floor = token_ranges
        .iter()
        .filter(|r| r.end <= cursor_byte)
        .map(|r| r.end)
        .max()
        .unwrap_or(0);

    let mut word_start = chip_floor;
    for (idx, ch) in before[chip_floor..].char_indices().rev() {
        if ch.is_whitespace() {
            word_start = chip_floor + idx + ch.len_utf8();
            break;
        }
    }
    let word = &before[word_start..];
    if word.is_empty() {
        return None;
    }

    // Locate trigger char: either after leading opening brackets (`(@router`, `[/rev`),
    // or right after an opening bracket inside a call expression (`check(@router`).
    let mut trig_rel = 0usize;
    for (idx, ch) in word.char_indices() {
        if matches!(ch, '(' | '[' | '{') {
            trig_rel = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    let first_ch = word[trig_rel..].chars().next()?;
    let trig_offset = if matches!(first_ch, '/' | '@') {
        trig_rel
    } else {
        // Check for `ident(@query` where opening bracket immediately precedes `/` or `@`.
        let mut found = None;
        for (idx, ch) in word.char_indices().rev() {
            if matches!(ch, '(' | '[' | '{') {
                let after = idx + ch.len_utf8();
                if matches!(word[after..].chars().next(), Some('/' | '@')) {
                    found = Some(after);
                }
                break;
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
    let preceded_by_chip = token_ranges.iter().any(|r| r.end == abs_start);
    if abs_start > 0 && !preceded_by_chip {
        let prev = before[..abs_start].chars().next_back()?;
        if !is_boundary_char(prev) {
            return None;
        }
    }

    let query = &word[trig_offset + trig_char.len_utf8()..];
    // Never fire right before a space when the trigger itself has no query (`/| foo`, `@| bar`).
    if query.is_empty()
        && text[cursor_byte..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    {
        return None;
    }

    // Reject `/` containing another `/` (e.g. `/usr/bin` path).
    if kind == TriggerKind::Slash && query.contains('/') {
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

/// Result of splitting an `@` query into its search fragment, folder drill-in prefix,
/// and optional 1-based line range suffix (`@router.rs:10-20`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAtQuery {
    /// Query fragment with any valid trailing `:line` / `:start-end` removed.
    pub search_query: String,
    /// When `search_query` ends with `/` or drills into a subfolder (`src/foo`), the folder prefix (`"src/"`).
    pub dir_prefix: Option<String>,
    pub line_start: Option<u32>,
    pub line_end: Option<u32>,
    pub range_display: Option<String>,
}

/// Parses an `@` trigger query into search text + optional line range (`:N`, `:N-M`, `:N-`).
#[must_use]
pub fn parse_at_query(raw_query: &str) -> ParsedAtQuery {
    let trimmed = raw_query.trim();
    let (base, line_start, line_end) = split_line_range_suffix(trimmed);
    let range_display = format_line_range(line_start, line_end);
    let dir_prefix = base
        .rfind('/')
        .map(|slash| base[..=slash].to_owned())
        .filter(|p| !p.is_empty());
    ParsedAtQuery {
        search_query: base.to_owned(),
        dir_prefix,
        line_start,
        line_end,
        range_display,
    }
}

fn split_line_range_suffix(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((prefix, suffix)) = raw.rsplit_once(':') else {
        return (raw, None, None);
    };
    if prefix.is_empty() {
        return (raw, None, None);
    }
    // Keep matching the file while the user has just typed the trailing `:`.
    if suffix.is_empty() {
        return (prefix, None, None);
    }
    if let Some((start_s, end_s)) = suffix.split_once('-') {
        let Ok(start) = start_s.parse::<u32>() else {
            return (raw, None, None);
        };
        if start == 0 {
            return (raw, None, None);
        }
        if end_s.is_empty() {
            return (prefix, Some(start), None);
        }
        let Ok(end) = end_s.parse::<u32>() else {
            return (raw, None, None);
        };
        if end == 0 || start > end {
            return (raw, None, None);
        }
        return (prefix, Some(start), Some(end));
    }
    if let Ok(line) = suffix.parse::<u32>()
        && line >= 1
    {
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
/// `b/mod.rs`).
#[must_use]
pub fn disambiguate_file_labels(files: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut by_base: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
    for &(idx, path) in files {
        let (base, _) = split_file_path(path);
        by_base.entry(base).or_default().push((idx, path));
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
            for (idx, _) in group {
                labels.insert(idx, base.to_owned());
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
            let final_label = if segs.is_empty() {
                base.to_owned()
            } else {
                segs[segs.len() - take..].join("/")
            };
            labels.insert(idx, final_label);
        }
    }

    files
        .iter()
        .map(|&(idx, path)| {
            let lbl = labels
                .remove(&idx)
                .unwrap_or_else(|| split_file_path(path).0.to_owned());
            (idx, lbl)
        })
        .collect()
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
#[must_use]
pub fn match_text_indices(text: &str, query: &str) -> Option<(Vec<usize>, bool, i64)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some((Vec::new(), true, 0));
    }
    let text_chars: Vec<char> = text.chars().collect();
    let lower_chars: Vec<char> = text_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let q_chars: Vec<char> = q.chars().collect();
    if q_chars.len() > lower_chars.len() {
        return None;
    }

    // Contiguous substring search on char slices (exact Unicode-safe char indices).
    for start in 0..=lower_chars.len() - q_chars.len() {
        if lower_chars[start..start + q_chars.len()] == q_chars[..] {
            let indices: Vec<usize> = (start..start + q_chars.len()).collect();
            let word_start = start == 0 || is_word_sep(lower_chars[start - 1]);
            let bonus = if start == 0 {
                60
            } else if word_start {
                35
            } else {
                10
            } - (start as i64).min(30);
            return Some((indices, true, bonus));
        }
    }

    // Ordered subsequence fallback.
    let mut qi = 0usize;
    let mut indices = Vec::with_capacity(q_chars.len());
    for (ti, &ch) in lower_chars.iter().enumerate() {
        if ch == q_chars[qi] {
            indices.push(ti);
            qi += 1;
            if qi == q_chars.len() {
                break;
            }
        }
    }
    if qi < q_chars.len() {
        return None;
    }

    let mut consecutive = 0usize;
    let mut word_starts = 0usize;
    let mut total_gap = 0usize;
    for (i, &idx) in indices.iter().enumerate() {
        if idx == 0 || is_word_sep(lower_chars[idx - 1]) {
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
    let q_len = q_chars.len();
    let strong = (word_starts >= q_len.min(2) && total_gap <= q_len * 4)
        || (q_len >= 2 && consecutive >= q_len - 1 && total_gap <= 2);
    let bonus = (word_starts as i64) * 18 + (consecutive as i64) * 12 - (total_gap as i64) * 4;
    Some((indices, strong, bonus))
}

/// Scores one candidate against `query`, reusing `palette::fuzzy_score`.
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
    let base = fuzzy_score(&q, title, keywords)?;
    if let Some((title_indices, strong, bonus)) = match_text_indices(title, &q) {
        let adjusted = if strong {
            base + bonus
        } else {
            (base / 2) + bonus
        };
        return Some(TriggerMatch {
            score: adjusted,
            strong,
            title_indices,
        });
    }
    // Matched via keywords/aliases/secondary metadata rather than title.
    let kw_strong = keyword_only_strong
        && match_text_indices(keywords, &q).is_some_and(|(_, strong, _)| strong);
    let adjusted = if kw_strong { base } else { base.min(240) };
    Some(TriggerMatch {
        score: adjusted,
        strong: kw_strong,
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
        let kw = format!("{} {}", a.id.slug(), a.aliases);
        if let Some(m) = score_candidate(q, &a.name, &kw, true) {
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
        act_rows.sort_by_key(|a| std::cmp::Reverse(a.score));
        skill_rows.sort_by_key(|a| std::cmp::Reverse(a.score));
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
        groups.sort_by_key(|a| std::cmp::Reverse(a.best_score));
    }
    groups
}

/// Computes initial highlighted row index: `None` when empty or on weak-only non-empty match.
#[must_use]
pub fn initial_active_index(query: &str, strong_flags: &[bool]) -> Option<usize> {
    if strong_flags.is_empty() {
        return None;
    }
    if !query.trim().is_empty() && !strong_flags.iter().any(|&s| s) {
        return None;
    }
    Some(0)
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

        let typing = parse_at_query("router.rs:10-");
        assert_eq!(typing.search_query, "router.rs");
        assert_eq!(typing.line_start, Some(10));
        assert_eq!(typing.line_end, None);

        let colon = parse_at_query("router.rs:");
        assert_eq!(colon.search_query, "router.rs");
        assert_eq!(colon.line_start, None);

        // Invalid: 0-based, reversed, non-numeric, empty path.
        for raw in ["router.rs:0", "router.rs:20-10", "router.rs:abc", ":10-20"] {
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
}
