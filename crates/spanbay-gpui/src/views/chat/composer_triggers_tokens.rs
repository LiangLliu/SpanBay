//! Inline atomic token persistence for drafts & queued turns, same-name file disambiguation,
//! and send-time `(text, skills, contexts)` extraction.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::{App, Context};
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::agent::model::QueuedTurn;
use spanbay_desktop::core::model::hub::HubPart;
use spanbay_desktop::persistence::PersistedDraftToken;
use spanbay_desktop::state::{
    ComposerChipMeta, context_ref_cache_key, disambiguate_file_labels, format_line_range,
};

use crate::bridge::runtime;
use crate::ui::{InlineToken, InputContent};

use super::ChatView;

/// Pending composer text + inline atomic tokens to restore on next render.
#[derive(Debug, Clone, Default)]
pub struct PendingComposerDraft {
    pub text: String,
    pub tokens: Vec<PersistedDraftToken>,
}

impl PendingComposerDraft {
    #[must_use]
    pub fn plain(text: String) -> Self {
        Self {
            text,
            tokens: Vec::new(),
        }
    }

    #[must_use]
    pub fn into_input_content(self) -> InputContent {
        let mut content = InputContent::new(self.text);
        for tok in self.tokens {
            let inline = InlineToken::new(tok.id, tok.text).with_label(tok.label);
            if let Ok(next) = content.clone().with_token(tok.start..tok.end, inline) {
                content = next;
            }
        }
        content
    }
}

/// Converts current `TextareaState` tokens into serializable [`PersistedDraftToken`] entries.
#[must_use]
pub fn snapshot_composer_tokens(content: &InputContent) -> Vec<PersistedDraftToken> {
    content
        .tokens()
        .iter()
        .map(|span| PersistedDraftToken {
            start: span.range().start,
            end: span.range().end,
            id: span.token().id().to_string(),
            text: span.token().text().to_string(),
            label: span.token().label().to_string(),
        })
        .collect()
}

/// Extracts `(trimmed_text, skills, contexts, persisted_tokens)` from an [`InputContent`].
#[must_use]
pub fn extract_payload_from_content(
    content: &InputContent,
) -> (
    String,
    Vec<String>,
    Vec<ContextRef>,
    Vec<PersistedDraftToken>,
) {
    let text = content.text().trim().to_owned();
    let mut skills = Vec::new();
    let mut contexts = Vec::new();
    for span in content.tokens() {
        let Some(meta) = ComposerChipMeta::from_token_id(span.token().id()) else {
            continue;
        };
        if let Some(sk) = meta.skill_name() {
            if !skills.iter().any(|existing: &String| existing == sk) {
                skills.push(sk.to_owned());
            }
        } else if let Some(ctx_ref) = meta.to_context_ref()
            && !contexts.contains(&ctx_ref)
        {
            contexts.push(ctx_ref);
        }
    }
    (text, skills, contexts, snapshot_composer_tokens(content))
}

impl ChatView {
    /// Captures current composer text + tokens as a [`PendingComposerDraft`].
    #[must_use]
    pub fn capture_composer_draft(&self, cx: &App) -> PendingComposerDraft {
        let content = self.composer.read(cx).content();
        PendingComposerDraft {
            text: content.text().to_string(),
            tokens: snapshot_composer_tokens(&content),
        }
    }

    /// Saves the current (or pending) composer text and inline tokens into `self.drafts`.
    pub fn save_composer_draft_for(&mut self, session_id: &str, cx: &App) {
        if session_id.is_empty() {
            return;
        }
        let draft = self
            .pending_draft_sync
            .clone()
            .unwrap_or_else(|| self.capture_composer_draft(cx));
        self.drafts
            .set_with_tokens(session_id, draft.text, draft.tokens);
        runtime(cx).save_chat_drafts(&self.drafts);
    }

    /// Loads a persisted draft (text + tokens) for `session_id` into `pending_draft_sync`.
    pub fn queue_load_draft_for(&mut self, session_id: &str) {
        let text = self.drafts.get(session_id).unwrap_or_default().to_owned();
        let tokens = self.drafts.get_tokens(session_id).to_vec();
        self.pending_draft_sync = Some(PendingComposerDraft { text, tokens });
    }

    /// Extracts `(text, skills, contexts, draft_backup)` from the composer textarea.
    #[must_use]
    pub fn extract_composer_payload(
        &mut self,
        cx: &App,
    ) -> (String, Vec<String>, Vec<ContextRef>, PendingComposerDraft) {
        let content = self.composer.read(cx).content();
        for span in content.tokens() {
            if let Some(meta) = ComposerChipMeta::from_token_id(span.token().id())
                && let Some(key) = meta
                    .to_context_ref()
                    .and_then(|r| context_ref_cache_key(&r))
            {
                self.triggers.chip_meta_cache.insert(key, meta);
            }
        }
        let (text, skills, contexts, tokens) = extract_payload_from_content(&content);
        let backup = PendingComposerDraft {
            text: content.text().to_string(),
            tokens,
        };
        (text, skills, contexts, backup)
    }

    /// Prepends and drains any queued inline diff review comments onto `text`.
    pub fn prepend_diff_comments(&mut self, text: String) -> String {
        if self.diff_comments.is_empty() {
            return text;
        }
        let prefix: String = self
            .diff_comments
            .drain(..)
            .map(|c| format!("> @{}:{} — {}", c.path, c.line, c.comment))
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            prefix
        } else {
            format!("{prefix}\n\n{text}")
        }
    }

    /// Reconstructs inline atomic tokens when loading a [`QueuedTurn`] for in-place editing.
    #[must_use]
    pub fn rebuild_queued_turn_content(&self, item: &QueuedTurn) -> InputContent {
        let mut text: String = item
            .parts
            .iter()
            .filter_map(|part| match part {
                HubPart::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        let mut metas: Vec<(ComposerChipMeta, bool)> = Vec::new();
        for sk in &item.skills {
            let desc = self
                .available_skills
                .iter()
                .find(|s| s.name == *sk)
                .map(|s| s.description.clone())
                .unwrap_or_default();
            metas.push((
                ComposerChipMeta::Skill {
                    name: sk.clone(),
                    description: desc,
                },
                false,
            ));
        }
        for val in &item.contexts {
            if let Ok(ctx_ref) = serde_json::from_value::<ContextRef>(val.clone())
                && let Some(entry) = self.meta_for_context_ref(&ctx_ref)
            {
                metas.push(entry);
            }
        }

        let mut occupied: Vec<Range<usize>> = Vec::new();
        let mut planned: Vec<(Range<usize>, ComposerChipMeta)> = Vec::new();
        let mut missing: Vec<ComposerChipMeta> = Vec::new();
        for (meta, is_fallback_id) in metas {
            let needle = meta.raw_text();
            if let Some(range) = find_unoccupied(&text, &needle, &occupied) {
                occupied.push(range.clone());
                planned.push((range, meta));
            } else if is_fallback_id {
                // Cold cache: adopt an existing unoccupied `@...` mention in `parts` instead of
                // prepending a duplicate `@<id>` prefix.
                if let Some((range, adopted)) =
                    adopt_existing_mention_for_fallback(&text, &occupied, &meta)
                {
                    occupied.push(range.clone());
                    planned.push((range, adopted));
                } else if !text.contains('@') {
                    missing.push(meta);
                }
            } else {
                missing.push(meta);
            }
        }
        if !missing.is_empty() {
            let mut prefix = String::new();
            let mut prepended = Vec::new();
            for meta in missing {
                let raw = meta.raw_text();
                let start = prefix.len();
                prefix.push_str(&raw);
                let end = prefix.len();
                prefix.push(' ');
                prepended.push((start..end, meta));
            }
            let shift = prefix.len();
            prefix.push_str(&text);
            text = prefix;
            for (r, _) in &mut planned {
                r.start += shift;
                r.end += shift;
            }
            planned.extend(prepended);
        }

        planned.sort_by_key(|(r, _)| r.start);
        let mut content = InputContent::new(text);
        for (range, meta) in planned {
            let tok =
                InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
            if let Ok(next) = content.clone().with_token(range, tok) {
                content = next;
            }
        }
        content
    }

    /// Resolves rich chip display metadata for `ctx_ref`; returns `(meta, is_fallback_id)`.
    fn meta_for_context_ref(&self, ctx_ref: &ContextRef) -> Option<(ComposerChipMeta, bool)> {
        if let Some(key) = context_ref_cache_key(ctx_ref)
            && let Some(cached) = self.triggers.chip_meta_cache.get(&key)
        {
            return Some((cached.clone(), false));
        }
        match ctx_ref {
            ContextRef::File {
                path,
                line_start,
                line_end,
            } => Some((
                ComposerChipMeta::File {
                    path: path.clone(),
                    line_start: *line_start,
                    line_end: *line_end,
                    bytes: None,
                },
                false,
            )),
            ContextRef::Folder { path } => {
                Some((ComposerChipMeta::Folder { path: path.clone() }, false))
            }
            ContextRef::Request {
                workspace_id,
                request_id,
            } => Some((
                ComposerChipMeta::Request {
                    workspace_id: workspace_id.clone(),
                    request_id: request_id.clone(),
                    method: String::new(),
                    name: request_id.clone(),
                    detail: String::new(),
                },
                true,
            )),
            ContextRef::History {
                workspace_id,
                history_id,
            } => Some((
                ComposerChipMeta::History {
                    workspace_id: workspace_id.clone(),
                    history_id: history_id.clone(),
                    name: history_id.clone(),
                    detail: String::new(),
                },
                true,
            )),
            ContextRef::Environment {
                workspace_id,
                environment_id,
            } => {
                let found = self.environments.iter().find(|e| e.id == *environment_id);
                let name = found.map_or_else(|| environment_id.clone(), |e| e.name.clone());
                Some((
                    ComposerChipMeta::Environment {
                        workspace_id: workspace_id.clone(),
                        environment_id: environment_id.clone(),
                        name,
                        detail: String::new(),
                    },
                    found.is_none(),
                ))
            }
            ContextRef::Flow {
                workspace_id,
                flow_id,
            } => Some((
                ComposerChipMeta::Flow {
                    workspace_id: workspace_id.clone(),
                    flow_id: flow_id.clone(),
                    name: flow_id.clone(),
                    detail: String::new(),
                },
                true,
            )),
            ContextRef::MockServer {
                workspace_id,
                mock_server_id,
            } => Some((
                ComposerChipMeta::MockServer {
                    workspace_id: workspace_id.clone(),
                    mock_server_id: mock_server_id.clone(),
                    name: mock_server_id.clone(),
                    detail: String::new(),
                },
                true,
            )),
            ContextRef::ChatSession { session_id } => {
                let found = self.sessions.iter().find(|s| s.id == *session_id);
                let name = found.map_or_else(|| session_id.clone(), |s| s.title.clone());
                Some((
                    ComposerChipMeta::ChatSession {
                        session_id: session_id.clone(),
                        name,
                        detail: String::new(),
                    },
                    found.is_none(),
                ))
            }
            _ => None,
        }
    }

    /// Recomputes minimal disambiguating labels for all inline file tokens in the composer.
    pub fn recompute_file_chip_disambiguation(&mut self, cx: &mut Context<Self>) {
        let content = self.composer.read(cx).content();
        let spans = content.tokens();
        if spans.is_empty() {
            return;
        }
        let mut file_paths: Vec<(usize, String)> = Vec::new();
        for (idx, span) in spans.iter().enumerate() {
            if let Some(ComposerChipMeta::File { path, .. }) =
                ComposerChipMeta::from_token_id(span.token().id())
            {
                file_paths.push((idx, path));
            }
        }
        if file_paths.is_empty() {
            return;
        }
        let borrowed: Vec<(usize, &str)> =
            file_paths.iter().map(|(i, p)| (*i, p.as_str())).collect();
        let label_map: HashMap<usize, String> =
            disambiguate_file_labels(&borrowed).into_iter().collect();

        let mut changed = false;
        let mut rebuilt = InputContent::new(content.text().clone());
        for (idx, span) in spans.iter().enumerate() {
            let new_label = label_map
                .get(&idx)
                .map(String::as_str)
                .unwrap_or_else(|| span.token().label().as_ref());
            if new_label != span.token().label().as_ref() {
                changed = true;
            }
            let tok = InlineToken::new(span.token().id().clone(), span.token().text().clone())
                .with_label(new_label.to_owned());
            if let Ok(next) = rebuilt.clone().with_token(span.range(), tok) {
                rebuilt = next;
            }
        }
        if changed {
            self.composer.update(cx, |c, cx| {
                let _ = c.set_tokens(rebuilt, cx);
            });
        }
    }
}

fn find_unoccupied(text: &str, needle: &str, occupied: &[Range<usize>]) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let mut scan = 0usize;
    while let Some(rel) = text[scan..].find(needle) {
        let start = scan + rel;
        let end = start + needle.len();
        if !occupied.iter().any(|r| r.start < end && start < r.end) {
            return Some(start..end);
        }
        scan = start + 1;
        while scan < text.len() && !text.is_char_boundary(scan) {
            scan += 1;
        }
    }
    None
}

/// Formats an inline file chip's full tooltip path (`path:10-20` or `path`).
#[must_use]
pub fn format_chip_file_tooltip_path(
    path: &str,
    line_start: Option<u32>,
    line_end: Option<u32>,
) -> String {
    match format_line_range(line_start, line_end) {
        Some(r) => format!("{path}:{r}"),
        None => path.to_owned(),
    }
}

/// Matches an existing unoccupied `@METHOD <name>` span in `text` for cold-cache Request backfill
/// so editing a persisted queued turn restores its chip without prepending a duplicate `@<id>`.
fn adopt_existing_mention_for_fallback(
    text: &str,
    occupied: &[Range<usize>],
    meta: &ComposerChipMeta,
) -> Option<(Range<usize>, ComposerChipMeta)> {
    let ComposerChipMeta::Request {
        workspace_id,
        request_id,
        detail,
        ..
    } = meta
    else {
        return None;
    };
    const METHODS: [&str; 7] = [
        "@GET ",
        "@POST ",
        "@PUT ",
        "@PATCH ",
        "@DELETE ",
        "@HEAD ",
        "@OPTIONS ",
    ];
    for prefix in METHODS {
        let mut scan = 0usize;
        while let Some(rel) = text[scan..].find(prefix) {
            let start = scan + rel;
            let name_start = start + prefix.len();
            let rest = &text[name_start..];
            let name_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let end = name_start + name_len;
            if name_len > 0 && !occupied.iter().any(|r| r.start < end && start < r.end) {
                let method = prefix.trim_start_matches('@').trim().to_owned();
                let name = text[name_start..end].to_owned();
                return Some((
                    start..end,
                    ComposerChipMeta::Request {
                        workspace_id: workspace_id.clone(),
                        request_id: request_id.clone(),
                        method,
                        name,
                        detail: detail.clone(),
                    },
                ));
            }
            scan = start + 1;
            while scan < text.len() && !text.is_char_boundary(scan) {
                scan += 1;
            }
        }
    }
    None
}
