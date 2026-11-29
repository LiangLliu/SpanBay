//! Pure Layer 2 logic for `@` trigger ranking, `<context>` user-message separation,
//! and lossless queued-turn chip reconstruction (UI-framework-agnostic).

use std::collections::HashMap;
use std::ops::Range;

use spanbay_core::agent::dto::ContextRef;
use spanbay_core::agent::model::{
    AgentMessage, AgentSessionSummary, AgentSkill, QueuedTurn, context_block_label,
    user_visible_text,
};
use spanbay_core::app::{EnvironmentDto, WorkspaceEntryKind, WorkspaceSearchEntry};
use spanbay_core::model::hub::{HubDocumentSource, HubImage, HubPart};

use crate::persistence::PersistedDraftToken;

use super::composer_triggers::{
    ComposerChipMeta, ParsedAtQuery, SpanBayObjectGroup, context_ref_cache_key, elide_middle_dir,
    match_text_indices, parse_at_query, sanitize_token_field, score_candidate, split_file_path,
};
use super::composer_triggers_data::CachedSpanBayObjects;

/// Maximum ranked SpanBay object rows returned per group after full-list scoring.
const MAX_OBJECT_ROWS_PER_GROUP: usize = 60;

/// One structured mention parsed from a `<context kind="…" label="…">…</context>` part
/// inside a persisted user message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMessageMention {
    pub kind: String,
    pub id: Option<String>,
    pub label: String,
}

/// User-authored text separated from attached `<context ...>...</context>` blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserMessageDisplay {
    pub user_text: String,
    pub mentions: Vec<UserMessageMention>,
}

/// Parses a single legacy `HubPart::Text` string if it is a generated `<context ...>` block,
/// using core's [`context_block_label`] validator.
#[must_use]
pub fn parse_context_block(text: &str) -> Option<UserMessageMention> {
    let label = context_block_label(text)?;
    let head = text.lines().next()?;
    let kind = extract_xml_attr(head, "kind")?;
    let id = extract_xml_attr(head, "id");
    Some(UserMessageMention {
        kind: kind.to_owned(),
        id: id.map(str::to_owned),
        label: label.to_owned(),
    })
}

fn extract_xml_attr<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!(" {name}=\"");
    let start = head.find(&needle)? + needle.len();
    let rest = head.get(start..)?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Splits a persisted [`AgentMessage`] into user-authored text (via core's
/// [`AgentMessage::user_visible_text`]) and structured mention chips (preferring
/// `msg.meta.contexts`, falling back to legacy `<context>` XML blocks).
#[must_use]
pub fn split_agent_message_display(msg: &AgentMessage) -> UserMessageDisplay {
    let user_text = msg.user_visible_text();
    let mentions = if !msg.meta.contexts.is_empty() {
        msg.meta
            .contexts
            .iter()
            .map(|c| UserMessageMention {
                kind: c.kind.clone(),
                id: c.id.clone(),
                label: c.label.clone(),
            })
            .collect()
    } else {
        msg.parts
            .iter()
            .filter_map(|p| match p {
                HubPart::Text { text, .. } => parse_context_block(text),
                _ => None,
            })
            .collect()
    };
    UserMessageDisplay {
        user_text,
        mentions,
    }
}

/// Splits raw message `parts` into user-authored prose (via core's [`user_visible_text`])
/// and legacy `<context>` mentions.
#[must_use]
pub fn split_user_message_parts(parts: &[HubPart]) -> UserMessageDisplay {
    let user_text = user_visible_text(parts);
    let mentions = parts
        .iter()
        .filter_map(|part| match part {
            HubPart::Text { text, .. } => parse_context_block(text),
            _ => None,
        })
        .collect();
    UserMessageDisplay {
        user_text,
        mentions,
    }
}

/// Returns only the user-authored text from message `parts`, excluding `<context>` blocks.
#[must_use]
pub fn user_authored_text(parts: &[HubPart]) -> String {
    user_visible_text(parts)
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
        http_method: Option<String>,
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
                    (m.score + bonus + 40, !stale && is_strong, inds)
                }
                (None, Some(m)) => (m.score, !stale && m.strong, Vec::new()),
                _ if stale => (-100 - (ix as i64), false, Vec::new()),
                _ => continue,
            }
        };

        let secondary = if let Some(prefix) = drill_prefix {
            prefix.to_owned()
        } else if dir.is_empty() {
            input.root_label.to_owned()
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
        rows.sort_by_key(|a| std::cmp::Reverse(a.score));
    }
    rows
}

fn build_object_group_rows(
    group: SpanBayObjectGroup,
    query: &str,
    object_cache: Option<&CachedSpanBayObjects>,
) -> Vec<RankedAtRow> {
    let Some(items) = object_cache.and_then(|c| c.by_group.get(&group)) else {
        return Vec::new();
    };
    // Requests and History carry URL/path identity in `detail`, so exact/prefix URL matches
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
            let method_kw = it.http_method.as_deref().unwrap_or("");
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
                http_method: it.http_method.clone(),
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
    let mut planned: Vec<(Range<usize>, ComposerChipMeta)> = Vec::new();
    let mut to_prepend: Vec<ComposerChipMeta> = Vec::new();

    for (meta, is_cold_generic) in metas {
        if !is_cold_generic {
            let needle = meta.raw_text();
            if let Some(range) = find_unoccupied_bounded(&text, &needle, &occupied) {
                occupied.push(range.clone());
                planned.push((range, meta));
                continue;
            }
        }
        to_prepend.push(meta);
    }

    if !to_prepend.is_empty() {
        let mut prefix = String::new();
        let mut prepended = Vec::new();
        for meta in to_prepend {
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
    let tokens: Vec<PersistedDraftToken> = planned
        .into_iter()
        .map(|(range, meta)| PersistedDraftToken {
            start: range.start,
            end: range.end,
            id: meta.to_token_id(),
            text: meta.raw_text(),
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
fn find_unoccupied_bounded(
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
                .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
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
                            | '）'
                            | '】'
                            | '」'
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
mod tests {
    use super::*;
    use crate::state::SpanBayObjectItem;
    use spanbay_core::model::hub::{HubDocument, HubDocumentSource, HubImage};

    #[test]
    fn splits_context_xml_blocks_from_user_authored_text_and_keeps_literal_tags() {
        let parts = vec![
            HubPart::text("Please review these two items"),
            HubPart::text(
                "<context kind=\"file\" label=\"src/router.rs:10-20\">\nfn route() {}\n</context>",
            ),
            HubPart::text(
                "<context kind=\"request\" id=\"rq_1\" label=\"Request: POST /refunds\">\nURL: /v1/refunds\n</context>",
            ),
            HubPart::text("<context kind=\"x\"> is just literal text"),
        ];
        let disp = split_user_message_parts(&parts);
        assert_eq!(
            disp.user_text,
            "Please review these two items\n<context kind=\"x\"> is just literal text"
        );
        assert_eq!(disp.mentions.len(), 2);
        assert_eq!(disp.mentions[0].kind, "file");
        assert_eq!(disp.mentions[0].label, "src/router.rs:10-20");
        assert_eq!(disp.mentions[1].kind, "request");
        assert_eq!(disp.mentions[1].id.as_deref(), Some("rq_1"));
        assert_eq!(disp.mentions[1].label, "Request: POST /refunds");
    }

    #[test]
    fn reconstructs_queued_turn_from_structured_contexts_losslessly_on_cold_cache() {
        let ctxs = vec![
            ContextRef::Request {
                workspace_id: "ws1".into(),
                request_id: "req-post-order".into(),
            },
            ContextRef::Request {
                workspace_id: "ws1".into(),
                request_id: "req-get-order".into(),
            },
            ContextRef::History {
                workspace_id: "ws1".into(),
                history_id: "hist-502-abcdef".into(),
            },
            ContextRef::Flow {
                workspace_id: "ws1".into(),
                flow_id: "flow-checkout".into(),
            },
            ContextRef::MockServer {
                workspace_id: "ws1".into(),
                mock_server_id: "mock-billing".into(),
            },
            ContextRef::Environment {
                workspace_id: "ws1".into(),
                environment_id: "env-prod-unloaded".into(),
            },
            ContextRef::ChatSession {
                session_id: "chat-prev-unloaded".into(),
            },
            ContextRef::Folder { path: "src".into() },
            ContextRef::File {
                path: "src/router.rs".into(),
                line_start: Some(10),
                line_end: Some(20),
            },
        ];
        let item = QueuedTurn {
            id: "q1".into(),
            session_id: "s1".into(),
            ord: 0,
            parts: vec![
                HubPart::text("@POST Create Order and @GET List Orders @src/router.rs:10-20"),
                HubPart::Image {
                    image: HubImage::AttachmentRef {
                        attachment_id: "att-img-1".into(),
                        media_type: "image/png".into(),
                    },
                },
                HubPart::Document {
                    document: HubDocument {
                        media_type: "application/pdf".into(),
                        name: Some("spec.pdf".into()),
                        source: HubDocumentSource::AttachmentRef {
                            attachment_id: "att-pdf-2".into(),
                        },
                    },
                },
            ],
            skills: vec!["rust-review".into()],
            contexts: ctxs
                .iter()
                .map(|c| serde_json::to_value(c).expect("serialize ContextRef"))
                .collect(),
            created_at_ms: 1,
        };

        let draft = reconstruct_queued_turn_draft(&item, &[], &HashMap::new(), &[], &[]);
        let recovered_refs: Vec<ContextRef> = draft
            .tokens
            .iter()
            .filter_map(|t| ComposerChipMeta::from_token_id(&t.id)?.to_context_ref())
            .collect();
        for expected in &ctxs {
            assert!(
                recovered_refs.contains(expected),
                "missing context ref after cold-cache reconstruction: {expected:?}"
            );
        }
        assert_eq!(recovered_refs.len(), ctxs.len());
        // Folder `@src/` must NOT match inside `@src/router.rs:10-20`.
        let file_tok = draft
            .tokens
            .iter()
            .find(|t| t.text == "@src/router.rs:10-20")
            .expect("file token");
        let folder_tok = draft
            .tokens
            .iter()
            .find(|t| t.text == "@src/")
            .expect("folder token");
        assert!(
            folder_tok.end <= file_tok.start || file_tok.end <= folder_tok.start,
            "folder and file tokens must never overlap"
        );
        // Non-text attachments must be captured for lossless save.
        assert_eq!(
            draft.non_text_attachment_ids,
            vec!["att-img-1".to_owned(), "att-pdf-2".to_owned()]
        );
        // Cold-cache object refs flagged for off-thread label resolution.
        assert_eq!(draft.unresolved_refs.len(), 7);
    }

    #[test]
    fn stale_file_results_are_not_preselected_ranked_real_and_dropped_on_dir_change() {
        let stale_files = vec![WorkspaceSearchEntry {
            path: "README.md".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(512),
        }];
        let mut by_group = HashMap::new();
        by_group.insert(
            SpanBayObjectGroup::Requests,
            vec![SpanBayObjectItem {
                group: SpanBayObjectGroup::Requests,
                name: "Refunds".into(),
                http_method: Some("POST".into()),
                detail: "https://api.acme.dev/v1/refunds".into(),
                meta: ComposerChipMeta::Request {
                    workspace_id: "ws1".into(),
                    request_id: "rq1".into(),
                    method: "POST".into(),
                    name: "Refunds".into(),
                    detail: "https://api.acme.dev/v1/refunds".into(),
                },
            }],
        );
        let obj_cache = CachedSpanBayObjects { by_group };

        // Case A: search in-flight in same folder -> real SpanBay match beats stale file, stale is non-strong.
        let groups = rank_at_groups(&RankAtInput {
            raw_query: "refunds",
            dir_bound: true,
            root_label: "repo",
            cat_filter: None,
            file_results: &stale_files,
            file_results_dir_prefix: None,
            search_in_flight: true,
            object_cache: Some(&obj_cache),
        });
        assert_eq!(
            groups[0].kind,
            RankedAtGroupKind::ObjectGroup(SpanBayObjectGroup::Requests)
        );
        assert!(groups[0].rows[0].strong);
        let stale_group = groups
            .iter()
            .find(|g| g.kind == RankedAtGroupKind::Files)
            .expect("stale files retained during loading");
        assert!(!stale_group.rows[0].strong);
        assert!(stale_group.rows[0].score < 0);

        // Case B: stale-only results must NOT be pre-highlighted.
        let stale_only = rank_at_groups(&RankAtInput {
            raw_query: "zzz_unknown",
            dir_bound: true,
            root_label: "repo",
            cat_filter: None,
            file_results: &stale_files,
            file_results_dir_prefix: None,
            search_in_flight: true,
            object_cache: Some(&obj_cache),
        });
        let flags: Vec<bool> = stale_only
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.strong))
            .collect();
        assert_eq!(
            crate::state::initial_active_index("zzz_unknown", &flags),
            None
        );

        // Case C: drilling into an empty child folder drops parent stale files immediately.
        let drilled = rank_at_groups(&RankAtInput {
            raw_query: "empty_dir/",
            dir_bound: true,
            root_label: "repo",
            cat_filter: None,
            file_results: &stale_files,
            file_results_dir_prefix: None,
            search_in_flight: true,
            object_cache: Some(&obj_cache),
        });
        assert!(
            !drilled.iter().any(|g| matches!(
                g.kind,
                RankedAtGroupKind::InsideDir(_) | RankedAtGroupKind::Files
            )),
            "parent files must never appear under child folder header"
        );
    }

    #[test]
    fn path_like_at_queries_search_spanbay_objects_alongside_files() {
        let mut by_group = HashMap::new();
        by_group.insert(
            SpanBayObjectGroup::Requests,
            vec![
                SpanBayObjectItem {
                    group: SpanBayObjectGroup::Requests,
                    name: "Create refund".into(),
                    http_method: Some("POST".into()),
                    detail: "https://api.acme.dev/refunds".into(),
                    meta: ComposerChipMeta::Request {
                        workspace_id: "ws1".into(),
                        request_id: "rq1".into(),
                        method: "POST".into(),
                        name: "Create refund".into(),
                        detail: "https://api.acme.dev/refunds".into(),
                    },
                },
                SpanBayObjectItem {
                    group: SpanBayObjectGroup::Requests,
                    name: "List invoices".into(),
                    http_method: Some("GET".into()),
                    detail: "https://api.acme.dev/v1/invoices".into(),
                    meta: ComposerChipMeta::Request {
                        workspace_id: "ws1".into(),
                        request_id: "rq2".into(),
                        method: "GET".into(),
                        name: "List invoices".into(),
                        detail: "https://api.acme.dev/v1/invoices".into(),
                    },
                },
            ],
        );
        let obj_cache = CachedSpanBayObjects { by_group };

        for (q, expected_name) in [
            ("/refunds", "Create refund"),
            ("v1/invoices", "List invoices"),
        ] {
            let groups = rank_at_groups(&RankAtInput {
                raw_query: q,
                dir_bound: true,
                root_label: "repo",
                cat_filter: None,
                file_results: &[],
                file_results_dir_prefix: None,
                search_in_flight: false,
                object_cache: Some(&obj_cache),
            });
            assert!(
                !groups.is_empty(),
                "@{q} with bound dir must still surface SpanBay requests"
            );
            assert_eq!(groups[0].rows[0].name, expected_name);
            assert!(groups[0].rows[0].strong);
        }
    }
}
