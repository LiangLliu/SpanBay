//! Candidate grouping, fuzzy scoring, and display row assembly for composer `/` and `@` menus.

use std::path::Path;

use gpui_kit::App;
use spanbay_desktop::core::app::WorkspaceEntryKind;
use spanbay_desktop::state::{
    ComposerChipMeta, ParsedAtQuery, SlashActionId, SlashActionInput, SlashCandidateKind,
    SlashGroupId, SlashSkillInput, SpanBayObjectGroup, TriggerKind, elide_middle_dir,
    initial_active_index, match_text_indices, parse_at_query, rank_slash_groups, score_candidate,
    split_file_path,
};

use crate::ui::UiIcon;

use super::ChatView;
use super::composer_triggers::{TriggerDisplayGroup, TriggerDisplayRow, TriggerRowAction};

impl ChatView {
    /// Recomputes displayed candidate groups, flat actions, scroll child indices, and active row.
    pub fn rebuild_trigger_candidates(&mut self, cx: &App) {
        let Some(active) = self.triggers.active.clone() else {
            self.triggers.groups.clear();
            self.triggers.flat_actions.clear();
            self.triggers.scroll_child_indices.clear();
            self.triggers.active_idx = None;
            return;
        };

        let dir_bound = self.bound_workspace_dir().is_some();
        let groups = match active.kind {
            TriggerKind::Slash => self.build_slash_display_groups(&active.query, cx),
            TriggerKind::At => self.build_at_display_groups(&active.query, dir_bound, cx),
        };

        let mut flat_actions = Vec::new();
        let mut strong_flags = Vec::new();
        let mut scroll_indices = Vec::new();
        let mut child_ix = usize::from(active.kind == TriggerKind::At && !dir_bound);
        for g in &groups {
            child_ix += 1;
            for row in &g.rows {
                flat_actions.push(row.action.clone());
                strong_flags.push(row.strong);
                scroll_indices.push(child_ix);
                child_ix += 1;
            }
        }

        let effective_query = if active.kind == TriggerKind::At {
            parse_at_query(&active.query).search_query
        } else {
            active.query
        };
        let next_active = initial_active_index(&effective_query, &strong_flags);

        self.triggers.groups = groups;
        self.triggers.flat_actions = flat_actions;
        self.triggers.scroll_child_indices = scroll_indices;
        self.triggers.active_idx = next_active;
    }

    fn build_slash_display_groups(&self, query: &str, cx: &App) -> Vec<TriggerDisplayGroup> {
        let ch = crate::ui::tr(cx).chat();
        let actions = vec![
            SlashActionInput {
                id: SlashActionId::NewChat,
                name: ch.triggers_act_new_name().to_owned(),
                description: ch.triggers_act_new_desc().to_owned(),
                aliases: ch.triggers_act_new_aliases().to_owned(),
            },
            SlashActionInput {
                id: SlashActionId::Compact,
                name: ch.triggers_act_compact_name().to_owned(),
                description: ch.triggers_act_compact_desc().to_owned(),
                aliases: ch.triggers_act_compact_aliases().to_owned(),
            },
            SlashActionInput {
                id: SlashActionId::PlanMode,
                name: ch.triggers_act_plan_name().to_owned(),
                description: ch.triggers_act_plan_desc().to_owned(),
                aliases: ch.triggers_act_plan_aliases().to_owned(),
            },
            SlashActionInput {
                id: SlashActionId::OpenReview,
                name: ch.triggers_act_review_name().to_owned(),
                description: ch.triggers_act_review_desc().to_owned(),
                aliases: ch.triggers_act_review_aliases().to_owned(),
            },
            SlashActionInput {
                id: SlashActionId::Density,
                name: ch.triggers_act_density_name().to_owned(),
                description: ch.triggers_act_density_desc().to_owned(),
                aliases: ch.triggers_act_density_aliases().to_owned(),
            },
            SlashActionInput {
                id: SlashActionId::ClearQueue,
                name: ch.triggers_act_clear_queue_name().to_owned(),
                description: ch.triggers_act_clear_queue_desc().to_owned(),
                aliases: ch.triggers_act_clear_queue_aliases().to_owned(),
            },
        ];
        let skills: Vec<SlashSkillInput> = self
            .available_skills
            .iter()
            .filter(|s| s.enabled)
            .map(|s| SlashSkillInput {
                name: s.name.clone(),
                description: s.description.clone(),
            })
            .collect();

        rank_slash_groups(query, &actions, &skills)
            .into_iter()
            .map(|g| {
                let header = match g.id {
                    SlashGroupId::Actions => ch.triggers_group_actions().to_owned(),
                    SlashGroupId::Skills => ch.triggers_group_skills().to_owned(),
                };
                let rows = g
                    .rows
                    .into_iter()
                    .map(|r| match r.kind {
                        SlashCandidateKind::Action(act) => TriggerDisplayRow {
                            id_key: format!("act-{}", act.slug()),
                            glyph: slash_action_icon(act),
                            http_method: None,
                            name: r.display_name,
                            highlight_indices: r.highlight_indices,
                            name_mono: false,
                            range_suffix: None,
                            secondary: r.secondary,
                            secondary_mono: false,
                            badge: ch.triggers_badge_action().to_owned(),
                            strong: r.strong,
                            action: TriggerRowAction::SlashAction(act),
                        },
                        SlashCandidateKind::Skill { name, description } => TriggerDisplayRow {
                            id_key: format!("skill-{name}"),
                            glyph: UiIcon::Sparkles,
                            http_method: None,
                            name: r.display_name,
                            highlight_indices: r.highlight_indices,
                            name_mono: true,
                            range_suffix: None,
                            secondary: r.secondary,
                            secondary_mono: false,
                            badge: ch.triggers_badge_skill().to_owned(),
                            strong: r.strong,
                            action: TriggerRowAction::InsertChip(ComposerChipMeta::Skill {
                                name,
                                description,
                            }),
                        },
                    })
                    .collect();
                TriggerDisplayGroup { header, rows }
            })
            .collect()
    }

    fn build_at_display_groups(
        &self,
        raw_query: &str,
        dir_bound: bool,
        cx: &App,
    ) -> Vec<TriggerDisplayGroup> {
        let ch = crate::ui::tr(cx).chat();
        let parsed = parse_at_query(raw_query);
        let q = parsed.search_query.trim();

        if let Some(cat) = self.triggers.cat_filter {
            let rows = self.build_object_group_rows(cat, q, cx);
            return if rows.is_empty() {
                Vec::new()
            } else {
                vec![TriggerDisplayGroup {
                    header: object_group_header(cat, cx),
                    rows: rows.into_iter().map(|(_, r)| r).collect(),
                }]
            };
        }

        if dir_bound && let Some(dir_prefix) = &parsed.dir_prefix {
            let sub_q = q.strip_prefix(dir_prefix.as_str()).unwrap_or("");
            let rows = self.build_file_rows(sub_q, &parsed, Some(dir_prefix), cx);
            return if rows.is_empty() {
                Vec::new()
            } else {
                vec![TriggerDisplayGroup {
                    header: ch.triggers_group_inside_dir(dir_prefix),
                    rows: rows.into_iter().map(|(_, r)| r).collect(),
                }]
            };
        }

        if q.is_empty() {
            let mut out = Vec::new();
            if dir_bound {
                let file_rows = self.build_file_rows("", &parsed, None, cx);
                if !file_rows.is_empty() {
                    out.push(TriggerDisplayGroup {
                        header: ch.triggers_group_files().to_owned(),
                        rows: file_rows.into_iter().map(|(_, r)| r).collect(),
                    });
                }
                let cat_rows: Vec<TriggerDisplayRow> = SpanBayObjectGroup::ALL
                    .iter()
                    .map(|&grp| {
                        let count = self
                            .triggers
                            .object_cache
                            .as_ref()
                            .and_then(|c| c.by_group.get(&grp))
                            .map_or(0, Vec::len);
                        TriggerDisplayRow {
                            id_key: format!("cat-{grp:?}"),
                            glyph: object_group_icon(grp),
                            http_method: None,
                            name: object_group_header(grp, cx),
                            highlight_indices: Vec::new(),
                            name_mono: false,
                            range_suffix: None,
                            secondary: ch.triggers_cat_browse(count),
                            secondary_mono: false,
                            badge: format!("{count} ›"),
                            strong: true,
                            action: TriggerRowAction::OpenCategory(grp),
                        }
                    })
                    .collect();
                out.push(TriggerDisplayGroup {
                    header: ch.triggers_group_objects().to_owned(),
                    rows: cat_rows,
                });
            } else {
                for &grp in &SpanBayObjectGroup::ALL {
                    let rows = self.build_object_group_rows(grp, "", cx);
                    if !rows.is_empty() {
                        out.push(TriggerDisplayGroup {
                            header: object_group_header(grp, cx),
                            rows: rows.into_iter().map(|(_, r)| r).collect(),
                        });
                    }
                }
            }
            return out;
        }

        let mut ranked_groups: Vec<(i64, TriggerDisplayGroup)> = Vec::new();
        if dir_bound {
            let file_rows = self.build_file_rows(q, &parsed, None, cx);
            if let Some(&(best, _)) = file_rows.first() {
                ranked_groups.push((
                    best,
                    TriggerDisplayGroup {
                        header: ch.triggers_group_files().to_owned(),
                        rows: file_rows.into_iter().map(|(_, r)| r).collect(),
                    },
                ));
            }
        }
        for &grp in &SpanBayObjectGroup::ALL {
            let obj_rows = self.build_object_group_rows(grp, q, cx);
            if let Some(&(best, _)) = obj_rows.first() {
                ranked_groups.push((
                    best,
                    TriggerDisplayGroup {
                        header: object_group_header(grp, cx),
                        rows: obj_rows.into_iter().map(|(_, r)| r).collect(),
                    },
                ));
            }
        }
        ranked_groups.sort_by_key(|a| std::cmp::Reverse(a.0));
        ranked_groups.into_iter().map(|(_, g)| g).collect()
    }

    fn build_file_rows(
        &self,
        highlight_q: &str,
        parsed: &ParsedAtQuery,
        drill_prefix: Option<&str>,
        cx: &App,
    ) -> Vec<(i64, TriggerDisplayRow)> {
        let ch = crate::ui::tr(cx).chat();
        let root_label = self
            .bound_workspace_dir()
            .and_then(|d| Path::new(d).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let mut scored: Vec<(i64, TriggerDisplayRow)> = Vec::new();
        for (ix, entry) in self.triggers.file_results.iter().enumerate() {
            let is_dir = entry.kind == WorkspaceEntryKind::Dir;
            let (base, dir) = split_file_path(&entry.path);
            let display_name = if is_dir {
                format!("{base}/")
            } else {
                base.to_owned()
            };

            let (score, strong, indices) = if highlight_q.is_empty() {
                let base_score = if is_dir { 1_050 } else { 1_000 } - (ix as i64);
                (base_score, true, Vec::new())
            } else {
                let name_hit = match_text_indices(base, highlight_q);
                let path_hit = score_candidate(highlight_q, base, &entry.path, true);
                match (name_hit, path_hit) {
                    (Some((inds, strong, bonus)), Some(m)) => (m.score + bonus + 40, strong, inds),
                    (None, Some(m)) => (m.score, m.strong, Vec::new()),
                    _ if self.triggers.search_in_flight => (500 - (ix as i64), true, Vec::new()),
                    _ => continue,
                }
            };

            let secondary = if let Some(prefix) = drill_prefix {
                prefix.to_owned()
            } else if dir.is_empty() {
                root_label.clone()
            } else {
                format!("{}/", elide_middle_dir(dir, 34))
            };

            let range_suffix = (!is_dir).then(|| parsed.range_display.clone()).flatten();
            let action = if is_dir {
                TriggerRowAction::Folder {
                    path: entry.path.clone(),
                }
            } else {
                TriggerRowAction::InsertChip(ComposerChipMeta::File {
                    path: entry.path.clone(),
                    line_start: parsed.line_start,
                    line_end: parsed.line_end,
                    bytes: entry.size,
                })
            };

            scored.push((
                score,
                TriggerDisplayRow {
                    id_key: format!("fs-{}", entry.path),
                    glyph: if is_dir {
                        UiIcon::Folder
                    } else {
                        UiIcon::FileCode
                    },
                    http_method: None,
                    name: display_name,
                    highlight_indices: indices,
                    name_mono: true,
                    range_suffix,
                    secondary,
                    secondary_mono: true,
                    badge: if is_dir {
                        ch.triggers_badge_folder().to_owned()
                    } else {
                        ch.triggers_badge_file().to_owned()
                    },
                    strong,
                    action,
                },
            ));
        }
        if !highlight_q.is_empty() && !self.triggers.search_in_flight {
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        }
        scored
    }

    fn build_object_group_rows(
        &self,
        group: SpanBayObjectGroup,
        query: &str,
        cx: &App,
    ) -> Vec<(i64, TriggerDisplayRow)> {
        let Some(items) = self
            .triggers
            .object_cache
            .as_ref()
            .and_then(|c| c.by_group.get(&group))
        else {
            return Vec::new();
        };
        let badge = object_group_badge(group, cx);
        let glyph = object_group_icon(group);
        let mut scored = Vec::new();
        for (ix, it) in items.iter().enumerate() {
            let (score, strong, indices) = if query.is_empty() {
                (800 - (ix as i64), true, Vec::new())
            } else {
                let kw = format!("{} {}", it.http_method.as_deref().unwrap_or(""), it.detail);
                let Some(m) = score_candidate(query, &it.name, &kw, false) else {
                    continue;
                };
                (m.score, m.strong, m.title_indices)
            };
            scored.push((
                score,
                TriggerDisplayRow {
                    id_key: format!("obj-{group:?}-{ix}"),
                    glyph,
                    http_method: it.http_method.clone(),
                    name: it.name.clone(),
                    highlight_indices: indices,
                    name_mono: it.http_method.is_some(),
                    range_suffix: None,
                    secondary: it.detail.clone(),
                    secondary_mono: false,
                    badge: badge.clone(),
                    strong,
                    action: TriggerRowAction::InsertChip(it.meta.clone()),
                },
            ));
        }
        if !query.is_empty() {
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        }
        scored
    }
}

fn slash_action_icon(id: SlashActionId) -> UiIcon {
    match id {
        SlashActionId::NewChat => UiIcon::Plus,
        SlashActionId::Compact => UiIcon::ChevronUp,
        SlashActionId::PlanMode => UiIcon::ListChecks,
        SlashActionId::OpenReview => UiIcon::FileDiff,
        SlashActionId::Density => UiIcon::Sliders,
        SlashActionId::ClearQueue => UiIcon::Trash,
    }
}

fn object_group_icon(group: SpanBayObjectGroup) -> UiIcon {
    match group {
        SpanBayObjectGroup::Requests => UiIcon::Send,
        SpanBayObjectGroup::History => UiIcon::History,
        SpanBayObjectGroup::Environments => UiIcon::Layers,
        SpanBayObjectGroup::Flows => UiIcon::Workflow,
        SpanBayObjectGroup::MockServers => UiIcon::Server,
        SpanBayObjectGroup::Chats => UiIcon::Chat,
    }
}

fn object_group_header(group: SpanBayObjectGroup, cx: &App) -> String {
    let ch = crate::ui::tr(cx).chat();
    match group {
        SpanBayObjectGroup::Requests => ch.triggers_group_requests().to_owned(),
        SpanBayObjectGroup::History => ch.triggers_group_history().to_owned(),
        SpanBayObjectGroup::Environments => ch.triggers_group_environments().to_owned(),
        SpanBayObjectGroup::Flows => ch.triggers_group_flows().to_owned(),
        SpanBayObjectGroup::MockServers => ch.triggers_group_mocks().to_owned(),
        SpanBayObjectGroup::Chats => ch.triggers_group_chats().to_owned(),
    }
}

fn object_group_badge(group: SpanBayObjectGroup, cx: &App) -> String {
    let ch = crate::ui::tr(cx).chat();
    match group {
        SpanBayObjectGroup::Requests => ch.triggers_badge_request().to_owned(),
        SpanBayObjectGroup::History => ch.triggers_badge_history().to_owned(),
        SpanBayObjectGroup::Environments => ch.triggers_badge_env().to_owned(),
        SpanBayObjectGroup::Flows => ch.triggers_badge_flow().to_owned(),
        SpanBayObjectGroup::MockServers => ch.triggers_badge_mock().to_owned(),
        SpanBayObjectGroup::Chats => ch.triggers_badge_chat().to_owned(),
    }
}
