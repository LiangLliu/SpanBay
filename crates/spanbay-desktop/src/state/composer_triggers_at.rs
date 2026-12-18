//! Pure Layer 2 logic for `@` trigger ranking, `<context>` user-message separation,
//! and lossless queued-turn chip reconstruction (UI-framework-agnostic).

use std::collections::HashMap;
use std::ops::Range;

use spanbay_core::agent::dto::ContextRef;
use spanbay_core::app::{EnvironmentDto, WorkspaceEntryKind, WorkspaceSearchEntry};
use spanbay_core::model::HttpMethod;
use spanbay_core::model::agent::parse_context_block;
use spanbay_core::model::agent::{
    AgentMessage, AgentSessionSummary, AgentSkill, MessageContextRef, QueuedTurn,
};
use spanbay_core::model::hub::{HubDocumentSource, HubImage, HubPart};

use crate::persistence::PersistedDraftToken;

use super::composer_triggers::{
    ComposerChipMeta, ParsedAtQuery, SpanBayObjectGroup, context_ref_cache_key, elide_middle_dir,
    is_trigger_left_boundary, match_text_indices, parse_at_query, sanitize_token_field,
    score_candidate, split_file_path,
};
use super::composer_triggers_data::CachedSpanBayObjects;

/// Maximum ranked SpanBay object rows returned per group after full-list scoring.
const MAX_OBJECT_ROWS_PER_GROUP: usize = 60;
/// Atomic inline token backing text used for cold-cache or unmatched reconstructed chips so the
/// composer buffer never contains synthetic human-readable placeholders like `@req · req-refu… `.
pub const SYNTHETIC_CHIP_SENTINEL: &str = "\u{FFFC}";
/// One structured mention from a persisted user message.
pub type UserMessageMention = MessageContextRef;

/// User-authored text separated from attached `<context ...>...</context>` blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserMessageDisplay {
    pub user_text: String,
    pub mentions: Vec<UserMessageMention>,
}

/// Splits a persisted [`AgentMessage`] into user-authored text and structured mention chips.
///
/// When `msg.meta.contexts` is present, only the parts matching `meta.contexts` are treated as
/// context blocks so user-typed `<context ...>` text in prose is never swallowed. For legacy
/// messages without `meta.contexts`, falls back to strict [`parse_context_block`] matching.
#[must_use]
pub fn split_agent_message_display(msg: &AgentMessage) -> UserMessageDisplay {
    if msg.meta.contexts.is_empty() {
        return split_user_message_parts(&msg.parts);
    }
    UserMessageDisplay {
        user_text: msg.user_visible_text(),
        mentions: msg.meta.contexts.clone(),
    }
}

/// Splits raw legacy message `parts` (without `meta.contexts`) into user-authored prose
/// and strict core-formatted `<context>` mentions.
#[must_use]
pub fn split_user_message_parts(parts: &[HubPart]) -> UserMessageDisplay {
    let mut user_chunks: Vec<&str> = Vec::new();
    let mut mentions: Vec<UserMessageMention> = Vec::new();
    for part in parts {
        if let HubPart::Text { text, .. } = part {
            if let Some(mention) = parse_context_block(text) {
                mentions.push(mention);
            } else {
                user_chunks.push(text.as_str());
            }
        }
    }
    UserMessageDisplay {
        user_text: user_chunks.join("\n"),
        mentions,
    }
}

/// Removes the given sorted/unsorted synthetic token byte ranges from `text` so user-submitted
/// text never contains [`SYNTHETIC_CHIP_SENTINEL`] placeholders.
#[must_use]
pub fn strip_synthetic_chip_ranges(text: &str, synthetic_ranges: &[Range<usize>]) -> String {
    if synthetic_ranges.is_empty() {
        return text.to_owned();
    }
    let mut ranges: Vec<Range<usize>> = synthetic_ranges
        .iter()
        .filter(|r| {
            r.start < r.end
                && r.end <= text.len()
                && text.is_char_boundary(r.start)
                && text.is_char_boundary(r.end)
        })
        .cloned()
        .collect();
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for r in ranges {
        if r.start >= cursor {
            out.push_str(&text[cursor..r.start]);
            cursor = r.end;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Result of planning atomic folds of resolved synthetic sentinel chips (`\u{FFFC}`) onto
/// matching mention text in the composer buffer without mutating partial state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticFoldPlan {
    pub text: String,
    pub tokens: Vec<PersistedDraftToken>,
    pub cursor: usize,
    pub folded_any: bool,
    /// `true` when a resolved synthetic chip matched text while the caret sat strictly inside the
    /// target range, so folding should retry once the caret leaves.
    pub deferred_for_cursor: bool,
}

/// Plans atomic folds of resolved [`SYNTHETIC_CHIP_SENTINEL`] tokens onto matching mention text.
///
/// Each candidate is validated against the exact post-removal text and shifted token spans so a
/// boundary mismatch (e.g. `hi\u{FFFC}@POST /refunds` -> `hi@POST /refunds`) leaves the original
/// synthetic token and its `ContextRef` intact instead of dropping it.
#[must_use]
pub fn plan_synthetic_chip_folds(
    text: &str,
    tokens: &[PersistedDraftToken],
    cursor: usize,
) -> SyntheticFoldPlan {
    let mut cur_text = text.to_owned();
    let mut cur_tokens = tokens.to_vec();
    let mut cur_cursor = cursor.min(cur_text.len());
    let mut folded_any = false;
    let mut deferred_for_cursor;

    loop {
        deferred_for_cursor = false;
        let mut next_step = None;
        for (idx, tok) in cur_tokens.iter().enumerate() {
            if tok.text != SYNTHETIC_CHIP_SENTINEL {
                continue;
            }
            if tok.start >= tok.end
                || tok.end > cur_text.len()
                || !cur_text.is_char_boundary(tok.start)
                || !cur_text.is_char_boundary(tok.end)
                || &cur_text[tok.start..tok.end] != SYNTHETIC_CHIP_SENTINEL
            {
                continue;
            }
            let Some(meta) = ComposerChipMeta::from_token_id(&tok.id) else {
                continue;
            };
            let raw = meta.raw_text();
            let synth_len = tok.end - tok.start;

            let mut cand_text = String::with_capacity(cur_text.len().saturating_sub(synth_len));
            cand_text.push_str(&cur_text[..tok.start]);
            cand_text.push_str(&cur_text[tok.end..]);

            let mut cand_occupied: Vec<Range<usize>> =
                Vec::with_capacity(cur_tokens.len().saturating_sub(1));
            for (j, other) in cur_tokens.iter().enumerate() {
                if j == idx {
                    continue;
                }
                if other.start >= tok.end {
                    cand_occupied.push((other.start - synth_len)..(other.end - synth_len));
                } else {
                    cand_occupied.push(other.start..other.end);
                }
            }

            let Some(target) = find_unoccupied_bounded(&cand_text, &raw, &cand_occupied) else {
                continue;
            };
            let cand_cursor = if cur_cursor >= tok.end {
                cur_cursor - synth_len
            } else if cur_cursor > tok.start {
                tok.start
            } else {
                cur_cursor
            };
            if target.start < cand_cursor && cand_cursor < target.end {
                deferred_for_cursor = true;
                continue;
            }
            next_step = Some((
                idx,
                tok.end,
                synth_len,
                cand_text,
                cand_cursor,
                target,
                meta,
                raw,
            ));
            break;
        }

        let Some((idx, synth_end, synth_len, cand_text, cand_cursor, target, meta, raw)) =
            next_step
        else {
            break;
        };

        let mut updated_tokens: Vec<PersistedDraftToken> = Vec::with_capacity(cur_tokens.len());
        for (j, mut other) in cur_tokens.into_iter().enumerate() {
            if j == idx {
                continue;
            }
            if other.start >= synth_end {
                other.start -= synth_len;
                other.end -= synth_len;
            }
            updated_tokens.push(other);
        }
        updated_tokens.push(PersistedDraftToken {
            start: target.start,
            end: target.end,
            id: meta.to_token_id(),
            text: raw,
            label: meta.base_label(),
        });
        updated_tokens.sort_by_key(|t| t.start);
        cur_text = cand_text;
        cur_tokens = updated_tokens;
        cur_cursor = cand_cursor;
        folded_any = true;
    }

    SyntheticFoldPlan {
        text: cur_text,
        tokens: cur_tokens,
        cursor: cur_cursor,
        folded_any,
        deferred_for_cursor,
    }
}

/// Returns UTF-8 byte ranges of bare [`SYNTHETIC_CHIP_SENTINEL`] characters in `text` that are not
/// covered by any inline token span.
#[must_use]
pub fn bare_synthetic_sentinel_ranges(
    text: &str,
    token_ranges: &[Range<usize>],
) -> Vec<Range<usize>> {
    if !text.contains(SYNTHETIC_CHIP_SENTINEL) {
        return Vec::new();
    }
    let len = SYNTHETIC_CHIP_SENTINEL.len();
    text.match_indices(SYNTHETIC_CHIP_SENTINEL)
        .map(|(start, _)| start..start + len)
        .filter(|r| {
            !token_ranges
                .iter()
                .any(|t| t.start <= r.start && r.end <= t.end)
        })
        .collect()
}

/// Formats clipboard text when copying a composer selection containing [`SYNTHETIC_CHIP_SENTINEL`].
///
/// Returns `None` when the selection contains no sentinel bytes so native copy runs unchanged.
/// Copies chip label text when only synthetic chip(s) are selected, and strips sentinels when
/// mixed with surrounding user text so bare `\u{FFFC}` never reaches the clipboard.
#[must_use]
pub fn format_composer_copy_text(
    text: &str,
    tokens: &[PersistedDraftToken],
    sel: Range<usize>,
) -> Option<String> {
    if sel.start >= sel.end
        || sel.end > text.len()
        || !text.is_char_boundary(sel.start)
        || !text.is_char_boundary(sel.end)
    {
        return None;
    }
    let slice = &text[sel.clone()];
    if !slice.contains(SYNTHETIC_CHIP_SENTINEL) {
        return None;
    }
    let stripped = slice.replace(SYNTHETIC_CHIP_SENTINEL, "");
    if !stripped.trim().is_empty() {
        return Some(stripped);
    }
    let labels: Vec<&str> = tokens
        .iter()
        .filter(|t| t.text == SYNTHETIC_CHIP_SENTINEL && t.start < sel.end && sel.start < t.end)
        .map(|t| t.label.as_str())
        .filter(|l| !l.is_empty())
        .collect();
    Some(labels.join(" "))
}

/// One ranked `@` candidate item produced by Layer 2 before GPUI view decoration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RankedAtRowKind {
    File {
        path: String,
        line_start: Option<u32>,
        line_end: Option<u32>,
        bytes: Option<u64>,
    },
    Folder {
        path: String,
    },
    Category {
        group: SpanBayObjectGroup,
        count: usize,
    },
    Object {
        group: SpanBayObjectGroup,
        http_method: Option<HttpMethod>,
        meta: ComposerChipMeta,
    },
}

/// One ranked `@` candidate row ready for thin GPUI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedAtRow {
    pub id_key: String,
    pub kind: RankedAtRowKind,
    pub name: String,
    pub highlight_indices: Vec<usize>,
    pub range_suffix: Option<String>,
    pub secondary: String,
    pub score: i64,
    pub strong: bool,
    pub stale: bool,
}

/// Group header kind for ranked `@` groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RankedAtGroupKind {
    Files,
    InsideDir(String),
    ObjectsCatalog,
    ObjectGroup(SpanBayObjectGroup),
}

/// One ranked `@` candidate group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedAtGroup {
    pub kind: RankedAtGroupKind,
    pub best_score: i64,
    pub has_fresh_strong: bool,
    pub rows: Vec<RankedAtRow>,
}

/// Pure inputs for [`rank_at_groups`].
pub struct RankAtInput<'a> {
    pub raw_query: &'a str,
    pub dir_bound: bool,
    pub root_label: &'a str,
    pub cat_filter: Option<SpanBayObjectGroup>,
    pub file_results: &'a [WorkspaceSearchEntry],
    pub file_results_dir_prefix: Option<&'a str>,
    pub search_in_flight: bool,
    pub object_cache: Option<&'a CachedSpanBayObjects>,
}

/// Ranks `@` candidates (files, folders, and all 6 SpanBay object groups) purely in Layer 2.
///
/// Invariants:
/// - Stale file results during an in-flight search are dropped if `dir_prefix` changed,
///   scored by their real score (never synthetic `500`), and marked `strong = false` so they
///   are never pre-highlighted or inserted accidentally on Enter.
/// - Path-like queries (`@/refunds`, `@v1/invoices`) search SpanBay objects alongside files
///   instead of early-returning into folder-only drill-in.
#[must_use]
pub fn rank_at_groups(input: &RankAtInput<'_>) -> Vec<RankedAtGroup> {
    let parsed = parse_at_query(input.raw_query);
    let q = parsed.search_query.trim();

    if let Some(cat) = input.cat_filter {
        let rows = build_object_group_rows(cat, q, input.object_cache);
        return if rows.is_empty() {
            Vec::new()
        } else {
            let best = rows.first().map_or(0, |r| r.score);
            let has_strong = rows.iter().any(|r| r.strong);
            vec![RankedAtGroup {
                kind: RankedAtGroupKind::ObjectGroup(cat),
                best_score: best,
                has_fresh_strong: has_strong,
                rows,
            }]
        };
    }

    if q.is_empty() {
        let mut out = Vec::new();
        if input.dir_bound {
            let file_rows = build_file_rows("", &parsed, None, input);
            if !file_rows.is_empty() {
                let best = file_rows.first().map_or(0, |r| r.score);
                let has_strong = file_rows.iter().any(|r| r.strong);
                out.push(RankedAtGroup {
                    kind: RankedAtGroupKind::Files,
                    best_score: best,
                    has_fresh_strong: has_strong,
                    rows: file_rows,
                });
            }
            let cat_rows: Vec<RankedAtRow> = SpanBayObjectGroup::ALL
                .iter()
                .map(|&grp| {
                    let count = input
                        .object_cache
                        .and_then(|c| c.by_group.get(&grp))
                        .map_or(0, Vec::len);
                    RankedAtRow {
                        id_key: format!("cat-{grp:?}"),
                        kind: RankedAtRowKind::Category { group: grp, count },
                        name: String::new(),
                        highlight_indices: Vec::new(),
                        range_suffix: None,
                        secondary: String::new(),
                        score: 500,
                        strong: true,
                        stale: false,
                    }
                })
                .collect();
            out.push(RankedAtGroup {
                kind: RankedAtGroupKind::ObjectsCatalog,
                best_score: 500,
                has_fresh_strong: true,
                rows: cat_rows,
            });
        } else {
            for &grp in &SpanBayObjectGroup::ALL {
                let rows = build_object_group_rows(grp, "", input.object_cache);
                if !rows.is_empty() {
                    let best = rows.first().map_or(0, |r| r.score);
                    out.push(RankedAtGroup {
                        kind: RankedAtGroupKind::ObjectGroup(grp),
                        best_score: best,
                        has_fresh_strong: true,
                        rows,
                    });
                }
            }
        }
        return out;
    }

    let mut ranked_groups: Vec<RankedAtGroup> = Vec::new();
    if input.dir_bound {
        if let Some(dir_prefix) = &parsed.dir_prefix {
            let sub_q = q.strip_prefix(dir_prefix.as_str()).unwrap_or("");
            let file_rows = build_file_rows(sub_q, &parsed, Some(dir_prefix), input);
            if !file_rows.is_empty() {
                let best = file_rows.first().map_or(0, |r| r.score);
                let has_strong = file_rows.iter().any(|r| r.strong);
                ranked_groups.push(RankedAtGroup {
                    kind: RankedAtGroupKind::InsideDir(dir_prefix.clone()),
                    best_score: best,
                    has_fresh_strong: has_strong,
                    rows: file_rows,
                });
            }
        } else {
            let file_rows = build_file_rows(q, &parsed, None, input);
            if !file_rows.is_empty() {
                let best = file_rows.first().map_or(0, |r| r.score);
                let has_strong = file_rows.iter().any(|r| r.strong);
                ranked_groups.push(RankedAtGroup {
                    kind: RankedAtGroupKind::Files,
                    best_score: best,
                    has_fresh_strong: has_strong,
                    rows: file_rows,
                });
            }
        }
    }

    // Always search SpanBay objects alongside files, including path-like queries (`@/refunds`, `@v1/invoices`).
    for &grp in &SpanBayObjectGroup::ALL {
        let obj_rows = build_object_group_rows(grp, q, input.object_cache);
        if !obj_rows.is_empty() {
            let best = obj_rows.first().map_or(0, |r| r.score);
            let has_strong = obj_rows.iter().any(|r| r.strong);
            ranked_groups.push(RankedAtGroup {
                kind: RankedAtGroupKind::ObjectGroup(grp),
                best_score: best,
                has_fresh_strong: has_strong,
                rows: obj_rows,
            });
        }
    }

    ranked_groups.sort_by(|a, b| {
        b.has_fresh_strong
            .cmp(&a.has_fresh_strong)
            .then_with(|| b.best_score.cmp(&a.best_score))
    });
    ranked_groups
}

fn build_file_rows(
    highlight_q: &str,
    parsed: &ParsedAtQuery,
    drill_prefix: Option<&str>,
    input: &RankAtInput<'_>,
) -> Vec<RankedAtRow> {
    // Drop stale rows immediately when drilling into a different folder prefix.
    if input.search_in_flight && parsed.dir_prefix.as_deref() != input.file_results_dir_prefix {
        return Vec::new();
    }
    let stale = input.search_in_flight;
    let mut rows: Vec<RankedAtRow> = Vec::new();

    for (ix, entry) in input.file_results.iter().enumerate() {
        let is_dir = entry.kind == WorkspaceEntryKind::Dir;
        let (base, dir) = split_file_path(&entry.path);
        let display_name = if is_dir {
            format!("{base}/")
        } else {
            base.to_owned()
        };

        let (score, strong, indices) = if highlight_q.is_empty() {
            let base_score = if is_dir { 1_050 } else { 1_000 } - (ix as i64);
            // Stale rows during an in-flight search are never pre-highlighted.
            (base_score, !stale, Vec::new())
        } else {
            let name_hit = match_text_indices(base, highlight_q);
            let path_hit = score_candidate(highlight_q, base, &entry.path, true);
            match (name_hit, path_hit) {
                (Some((inds, is_strong, bonus)), Some(m)) => {
                    let row_strong = !stale && (is_strong || m.strong);
                    let row_score = if is_strong {
                        m.score + bonus + 40
                    } else if m.strong {
                        m.score
                    } else {
                        m.score + bonus.clamp(-40, 40) + 40
                    };
                    (row_score, row_strong, inds)
                }
                (None, Some(m)) => (m.score, !stale && m.strong, Vec::new()),
                _ if stale => (-100 - (ix as i64), false, Vec::new()),
                _ => continue,
            }
        };

        let secondary = if dir.is_empty() {
            drill_prefix
                .map(str::to_owned)
                .unwrap_or_else(|| input.root_label.to_owned())
        } else {
            format!("{}/", elide_middle_dir(dir, 34))
        };

        let range_suffix = (!is_dir).then(|| parsed.range_display.clone()).flatten();
        let kind = if is_dir {
            RankedAtRowKind::Folder {
                path: entry.path.clone(),
            }
        } else {
            RankedAtRowKind::File {
                path: entry.path.clone(),
                line_start: parsed.line_start,
                line_end: parsed.line_end,
                bytes: entry.size,
            }
        };

        rows.push(RankedAtRow {
            id_key: format!("fs-{}", entry.path),
            kind,
            name: display_name,
            highlight_indices: indices,
            range_suffix,
            secondary,
            score,
            strong,
            stale,
        });
    }

    if !highlight_q.is_empty() {
        rows.sort_by(|a, b| b.strong.cmp(&a.strong).then_with(|| b.score.cmp(&a.score)));
    }
    rows
}

fn build_object_group_rows(
    group: SpanBayObjectGroup,
    query: &str,
    object_cache: Option<&CachedSpanBayObjects>,
) -> Vec<RankedAtRow> {
    let Some(cache) = object_cache else {
        return Vec::new();
    };
    let items = cache.items_for_group(group, query);
    if items.is_empty() {
        return Vec::new();
    }
    // (`@/refunds`, `@v1/invoices`) count as strong matches.
    let detail_strong = matches!(
        group,
        SpanBayObjectGroup::Requests | SpanBayObjectGroup::History
    );
    let mut rows = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        let (score, strong, indices) = if query.is_empty() {
            (800 - (ix as i64), true, Vec::new())
        } else {
            let best_title = score_candidate(query, &it.name, "", false);
            let method_kw = it.http_method.map_or("", HttpMethod::as_str);
            let best_detail = if !it.detail.is_empty() {
                score_candidate(query, "", &it.detail, detail_strong)
            } else {
                None
            };
            let best_method_name = if !method_kw.is_empty() {
                let combined = format!("{method_kw} {}", it.name);
                score_candidate(query, "", &combined, true)
            } else {
                None
            };
            let best = [best_title, best_detail, best_method_name]
                .into_iter()
                .flatten()
                .max_by_key(|m| (m.strong, m.score));
            let Some(m) = best else {
                continue;
            };
            // Keep title highlight indices only when title itself matched.
            let title_inds = match_text_indices(&it.name, query)
                .map(|(inds, _, _)| inds)
                .unwrap_or_default();
            (m.score, m.strong, title_inds)
        };
        let stable_id = it
            .meta
            .to_context_ref()
            .and_then(|r| context_ref_cache_key(&r))
            .unwrap_or_else(|| format!("obj-{group:?}-{ix}"));
        rows.push(RankedAtRow {
            id_key: stable_id,
            kind: RankedAtRowKind::Object {
                group,
                http_method: it.http_method,
                meta: it.meta.clone(),
            },
            name: it.name.clone(),
            highlight_indices: indices,
            range_suffix: None,
            secondary: it.detail.clone(),
            score,
            strong,
            stale: false,
        });
    }
    if !query.is_empty() {
        rows.sort_by(|a, b| b.strong.cmp(&a.strong).then_with(|| b.score.cmp(&a.score)));
    }
    rows.truncate(MAX_OBJECT_ROWS_PER_GROUP);
    rows
}

/// Pure Layer 2 result of reconstructing a persisted [`QueuedTurn`] for composer editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconstructedQueuedDraft {
    pub text: String,
    pub tokens: Vec<PersistedDraftToken>,
    /// Context references that lacked a warm display name and should be resolved off-thread.
    pub unresolved_refs: Vec<ContextRef>,
    /// Non-chip `ContextRef` variants (e.g. `Gateway`/`Probe`/`Assertion`) preserved losslessly.
    pub preserved_contexts: Vec<ContextRef>,
    /// Non-text `HubPart` items (images, PDFs, documents) from the queued turn to preserve on save.
    pub non_text_attachment_ids: Vec<String>,
}

/// Shortens an opaque object id for cold-cache fallback chip display (char-boundary safe).
#[must_use]
pub fn short_ref_id(id: &str) -> String {
    let clean = sanitize_token_field(id);
    let count = clean.chars().count();
    if count <= 8 {
        clean
    } else {
        let prefix: String = clean.chars().take(8).collect();
        format!("{prefix}…")
    }
}

/// Builds a lossless editable draft from a [`QueuedTurn`]'s structured `parts`, `skills`, and `contexts`.
///
/// Never uses fragile text-matching heuristics for cold-cache references: every `ContextRef`
/// becomes an inline chip directly (with a generic `kind · short_id` label when cold) or is
/// preserved in `preserved_contexts` if it has no chip representation.
#[must_use]
pub fn reconstruct_queued_turn_draft(
    item: &QueuedTurn,
    available_skills: &[AgentSkill],
    chip_meta_cache: &HashMap<String, ComposerChipMeta>,
    environments: &[EnvironmentDto],
    sessions: &[AgentSessionSummary],
) -> ReconstructedQueuedDraft {
    let mut text_chunks: Vec<&str> = Vec::new();
    let mut non_text_attachment_ids: Vec<String> = Vec::new();
    for part in &item.parts {
        match part {
            HubPart::Text { text, .. } => text_chunks.push(text.as_str()),
            HubPart::Image {
                image: HubImage::AttachmentRef { attachment_id, .. },
                ..
            } => non_text_attachment_ids.push(attachment_id.clone()),
            HubPart::Document { document } => {
                if let HubDocumentSource::AttachmentRef { attachment_id } = &document.source {
                    non_text_attachment_ids.push(attachment_id.clone());
                }
            }
            _ => {}
        }
    }
    let mut text = text_chunks.join("\n");

    let mut metas: Vec<(ComposerChipMeta, bool)> = Vec::new();
    let mut unresolved_refs: Vec<ContextRef> = Vec::new();
    let mut preserved_contexts: Vec<ContextRef> = Vec::new();

    for sk in &item.skills {
        let desc = available_skills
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
        let Ok(ctx_ref) = serde_json::from_value::<ContextRef>(val.clone()) else {
            continue;
        };
        match meta_for_context_ref(&ctx_ref, chip_meta_cache, environments, sessions) {
            Some((meta, needs_lookup)) => {
                if needs_lookup {
                    unresolved_refs.push(ctx_ref);
                }
                metas.push((meta, needs_lookup));
            }
            None => preserved_contexts.push(ctx_ref),
        }
    }

    let mut occupied: Vec<Range<usize>> = Vec::new();
    let mut planned: Vec<(Range<usize>, ComposerChipMeta, bool)> = Vec::new();
    let mut to_prepend: Vec<ComposerChipMeta> = Vec::new();

    for (meta, is_cold_generic) in metas {
        if !is_cold_generic {
            let needle = meta.raw_text();
            if let Some(range) = find_unoccupied_bounded(&text, &needle, &occupied) {
                occupied.push(range.clone());
                planned.push((range, meta, false));
                continue;
            }
        }
        to_prepend.push(meta);
    }

    if !to_prepend.is_empty() {
        let mut prefix = String::new();
        let mut prepended = Vec::new();
        for meta in to_prepend {
            let start = prefix.len();
            prefix.push_str(SYNTHETIC_CHIP_SENTINEL);
            let end = prefix.len();
            prepended.push((start..end, meta, true));
        }
        let shift = prefix.len();
        prefix.push_str(&text);
        text = prefix;
        for (r, _, _) in &mut planned {
            r.start += shift;
            r.end += shift;
        }
        planned.extend(prepended);
    }

    planned.sort_by_key(|(r, _, _)| r.start);
    let tokens: Vec<PersistedDraftToken> = planned
        .into_iter()
        .map(|(range, meta, is_synthetic)| PersistedDraftToken {
            start: range.start,
            end: range.end,
            id: meta.to_token_id(),
            text: if is_synthetic {
                SYNTHETIC_CHIP_SENTINEL.to_owned()
            } else {
                meta.raw_text()
            },
            label: meta.base_label(),
        })
        .collect();
    ReconstructedQueuedDraft {
        text,
        tokens,
        unresolved_refs,
        preserved_contexts,
        non_text_attachment_ids,
    }
}

fn meta_for_context_ref(
    ctx_ref: &ContextRef,
    chip_meta_cache: &HashMap<String, ComposerChipMeta>,
    environments: &[EnvironmentDto],
    sessions: &[AgentSessionSummary],
) -> Option<(ComposerChipMeta, bool)> {
    if let Some(key) = context_ref_cache_key(ctx_ref)
        && let Some(cached) = chip_meta_cache.get(&key)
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
                name: format!("req · {}", short_ref_id(request_id)),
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
                name: format!("hist · {}", short_ref_id(history_id)),
                detail: String::new(),
            },
            true,
        )),
        ContextRef::Environment {
            workspace_id,
            environment_id,
        } => {
            let found = environments.iter().find(|e| e.id == *environment_id);
            let name = found.map_or_else(
                || format!("env · {}", short_ref_id(environment_id)),
                |e| e.name.clone(),
            );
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
                name: format!("flow · {}", short_ref_id(flow_id)),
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
                name: format!("mock · {}", short_ref_id(mock_server_id)),
                detail: String::new(),
            },
            true,
        )),
        ContextRef::ChatSession { session_id } => {
            let found = sessions.iter().find(|s| s.id == *session_id);
            let name = found.map_or_else(
                || format!("chat · {}", short_ref_id(session_id)),
                |s| s.title.clone(),
            );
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

/// Finds an unoccupied occurrence of `needle` in `text` sitting on clean token boundaries
/// (so `@src/` never matches inside `@src/router.rs`).
pub fn find_unoccupied_bounded(
    text: &str,
    needle: &str,
    occupied: &[Range<usize>],
) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let mut scan = 0usize;
    while let Some(rel) = text[scan..].find(needle) {
        let start = scan + rel;
        let end = start + needle.len();
        let left_ok = start == 0
            || text[..start]
                .chars()
                .next_back()
                .is_some_and(is_trigger_left_boundary)
            || occupied.iter().any(|r| r.end == start);
        let right_ok = end == text.len()
            || text[end..].chars().next().is_some_and(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        ')' | ']'
                            | '}'
                            | ','
                            | ';'
                            | '!'
                            | '?'
                            | '，'
                            | '。'
                            | '、'
                            | '；'
                            | '！'
                            | '？'
                            | '）'
                            | '】'
                            | '」'
                            | '』'
                    )
            });
        if left_ok && right_ok && !occupied.iter().any(|r| r.start < end && start < r.end) {
            return Some(start..end);
        }
        scan = start + 1;
        while scan < text.len() && !text.is_char_boundary(scan) {
            scan += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests;
