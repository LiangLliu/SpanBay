//! Inline atomic token persistence for drafts & queued turns, same-name file disambiguation,
//! send-time `(text, skills, contexts)` extraction, and lossless queued-turn edit helpers.

use std::collections::HashMap;

use gpui_kit::{App, Context};
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::agent::model::{AgentAttachment, QueuedTurn};
use spanbay_desktop::core::app::agent_attachment_get_impl;
use spanbay_desktop::core::model::hub::{HubDocumentSource, HubImage, HubPart};
use spanbay_desktop::persistence::PersistedDraftToken;
use spanbay_desktop::state::{
    ComposerChipMeta, ReconstructedQueuedDraft, context_ref_cache_key, disambiguate_file_labels,
    format_line_range, reconstruct_queued_turn_draft, resolve_context_ref_metas,
};

use crate::bridge::{runtime, spawn_blocking_into};
use crate::ui::{InlineToken, InputContent};

use super::ChatView;
use super::types::DiffCommentChip;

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

/// Full composer submission backup restored verbatim if send / enqueue / steer / queue-save fails.
#[derive(Debug, Clone, Default)]
pub struct ComposerSubmitBackup {
    pub draft: PendingComposerDraft,
    pub attachments: Vec<AgentAttachment>,
    pub diff_comments: Vec<DiffCommentChip>,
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
    /// Returns `true` when there is nothing to submit (text, diff comments, attachments, contexts, skills).
    #[must_use]
    pub fn is_submit_empty(
        &self,
        raw_text: &str,
        skills: &[String],
        contexts: &[ContextRef],
    ) -> bool {
        raw_text.is_empty()
            && self.diff_comments.is_empty()
            && self.pending_attachments.is_empty()
            && contexts.is_empty()
            && skills.is_empty()
    }

    /// Captures current composer text + tokens as a [`PendingComposerDraft`].
    #[must_use]
    pub fn capture_composer_draft(&self, cx: &App) -> PendingComposerDraft {
        let content = self.composer.read(cx).content();
        PendingComposerDraft {
            text: content.text().to_string(),
            tokens: snapshot_composer_tokens(&content),
        }
    }

    /// Restores composer text, inline tokens, attachments, and diff comments after a failed submit.
    pub fn restore_composer_backup(&mut self, backup: ComposerSubmitBackup) {
        self.pending_draft_sync = Some(backup.draft);
        if self.pending_attachments.is_empty() {
            self.pending_attachments = backup.attachments;
        } else {
            for att in backup.attachments {
                if !self.pending_attachments.iter().any(|a| a.id == att.id) {
                    self.pending_attachments.push(att);
                }
            }
        }
        if self.diff_comments.is_empty() {
            self.diff_comments = backup.diff_comments;
        } else {
            let mut merged = backup.diff_comments;
            merged.append(&mut self.diff_comments);
            self.diff_comments = merged;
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

    /// Prepends and drains any queued inline diff review comments onto `text`, returning
    /// `(combined_text, drained_comments)` so callers can restore comments on failure.
    pub fn prepend_diff_comments_with_backup(
        &mut self,
        text: String,
    ) -> (String, Vec<DiffCommentChip>) {
        if self.diff_comments.is_empty() {
            return (text, Vec::new());
        }
        let drained = std::mem::take(&mut self.diff_comments);
        let prefix: String = drained
            .iter()
            .map(|c| format!("> @{}:{} — {}", c.path, c.line, c.comment))
            .collect::<Vec<_>>()
            .join("\n");
        let combined = if text.is_empty() {
            prefix
        } else {
            format!("{prefix}\n\n{text}")
        };
        (combined, drained)
    }

    /// Reconstructs an editable [`InputContent`] from a [`QueuedTurn`] via Layer 2 logic
    /// (lossless, structured `contexts`-first, no text-matching fallback).
    #[must_use]
    pub fn rebuild_queued_turn_content(
        &self,
        item: &QueuedTurn,
    ) -> (InputContent, ReconstructedQueuedDraft) {
        let reconstructed = reconstruct_queued_turn_draft(
            item,
            &self.available_skills,
            &self.triggers.chip_meta_cache,
            &self.environments,
            &self.sessions,
        );
        let draft = PendingComposerDraft {
            text: reconstructed.text.clone(),
            tokens: reconstructed.tokens.clone(),
        };
        (draft.into_input_content(), reconstructed)
    }

    /// Spawns off-thread metadata backfill for cold-cache context refs and attachment chips
    /// while editing a queued turn, upgrading labels in-place without disrupting user edits.
    pub fn hydrate_editing_queued_turn_async(
        &mut self,
        queue_id: String,
        unresolved_refs: Vec<ContextRef>,
        attachment_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if unresolved_refs.is_empty() && attachment_ids.is_empty() {
            return;
        }
        self.triggers.queue_edit_lookup_epoch =
            self.triggers.queue_edit_lookup_epoch.wrapping_add(1);
        let epoch = self.triggers.queue_edit_lookup_epoch;
        let sid_check = self.thread.session_id.clone();
        let lang = crate::ui::active_language(cx);
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let metas = if unresolved_refs.is_empty() {
                    HashMap::new()
                } else {
                    resolve_context_ref_metas(state, &unresolved_refs, lang)
                };
                let atts: Vec<AgentAttachment> = attachment_ids
                    .iter()
                    .filter_map(|id| agent_attachment_get_impl(state, id).ok())
                    .collect();
                (metas, atts)
            },
            move |this, (metas, atts), cx| {
                if this.thread.session_id != sid_check
                    || this.triggers.queue_edit_lookup_epoch != epoch
                    || this.editing_queue_id.as_deref() != Some(queue_id.as_str())
                {
                    return;
                }
                for (k, m) in &metas {
                    this.triggers.chip_meta_cache.insert(k.clone(), m.clone());
                }
                if !metas.is_empty() {
                    this.upgrade_composer_chip_metas(&metas, cx);
                }
                if !atts.is_empty() {
                    for att in atts {
                        let loaded_id = att.id.clone();
                        if !this.pending_attachments.iter().any(|a| a.id == loaded_id) {
                            this.pending_attachments.push(att);
                        }
                        this.triggers
                            .editing_queue_preserved_parts
                            .retain(|p| hub_part_attachment_id(p) != Some(loaded_id.as_str()));
                    }
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    fn upgrade_composer_chip_metas(
        &mut self,
        resolved: &HashMap<String, ComposerChipMeta>,
        cx: &mut Context<Self>,
    ) {
        let content = self.composer.read(cx).content();
        let spans = content.tokens();
        if spans.is_empty() {
            return;
        }
        let mut changed = false;
        let mut rebuilt = InputContent::new(content.text().clone());
        for span in spans {
            let upgraded = ComposerChipMeta::from_token_id(span.token().id())
                .and_then(|m| m.to_context_ref())
                .and_then(|r| context_ref_cache_key(&r))
                .and_then(|k| resolved.get(&k));
            let tok = if let Some(rich) = upgraded {
                changed = true;
                InlineToken::new(rich.to_token_id(), span.token().text().clone())
                    .with_label(rich.base_label())
            } else {
                span.token().clone()
            };
            if let Ok(next) = rebuilt.clone().with_token(span.range(), tok) {
                rebuilt = next;
            } else if let Ok(next) = rebuilt
                .clone()
                .with_token(span.range(), span.token().clone())
            {
                rebuilt = next;
            }
        }
        if changed {
            self.composer.update(cx, |c, cx| {
                let _ = c.set_tokens(rebuilt, cx);
            });
        }
    }

    /// Recomputes minimal disambiguating labels for all inline file tokens in the composer,
    /// never dropping chips even if a path contains control characters or is empty.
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
            } else if let Ok(next) = rebuilt
                .clone()
                .with_token(span.range(), span.token().clone())
            {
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

/// Extracts the `attachment_id` from an attachment-ref `HubPart`, if present.
#[must_use]
pub fn hub_part_attachment_id(part: &HubPart) -> Option<&str> {
    match part {
        HubPart::Image {
            image: HubImage::AttachmentRef { attachment_id, .. },
        } => Some(attachment_id.as_str()),
        HubPart::Document { document } => match &document.source {
            HubDocumentSource::AttachmentRef { attachment_id } => Some(attachment_id.as_str()),
            _ => None,
        },
        _ => None,
    }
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
