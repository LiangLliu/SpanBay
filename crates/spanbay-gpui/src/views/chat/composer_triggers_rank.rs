//! Thin Layer 3 view adapter converting Layer 2 `/` and `@` rankings into display rows.

use std::path::Path;

use gpui_kit::App;
use spanbay_desktop::state::{
    ComposerChipMeta, RankAtInput, RankedAtGroupKind, RankedAtRowKind, SlashActionId,
    SlashActionInput, SlashCandidateKind, SlashGroupId, SlashSkillInput, SpanBayObjectGroup,
    TriggerKind, initial_active_index, parse_at_query, rank_at_groups, rank_slash_groups,
};

use crate::ui::UiIcon;

use super::ChatView;

/// Actionable item represented by one selectable row in the trigger popup.
#[derive(Debug, Clone)]
pub enum TriggerRowAction {
    SlashAction(SlashActionId),
    InsertChip(ComposerChipMeta),
    OpenCategory(SpanBayObjectGroup),
    Folder { path: String },
}

/// Flat rendered row metadata stored in `ComposerTriggersState` so keyboard navigation is O(1).
#[derive(Debug, Clone)]
pub struct TriggerDisplayRow {
    pub id_key: String,
    pub glyph: UiIcon,
    pub http_method: Option<String>,
    pub name: String,
    pub highlight_indices: Vec<usize>,
    pub name_mono: bool,
    pub range_suffix: Option<String>,
    pub secondary: String,
    pub secondary_mono: bool,
    pub badge: String,
    pub strong: bool,
    pub action: TriggerRowAction,
}

/// One rendered group section in the trigger popup.
#[derive(Debug, Clone)]
pub struct TriggerDisplayGroup {
    pub header: String,
    pub rows: Vec<TriggerDisplayRow>,
}
impl ChatView {
    /// Recomputes displayed candidate groups, flat actions, scroll child indices, and active row.
    ///
    /// When `preserve_selection` is `true` (async file/object updates), keeps the user's current
    /// selection by stable item `id_key` if that row is still present.
    pub fn rebuild_trigger_candidates(&mut self, preserve_selection: bool, cx: &App) {
        let Some(active) = self.triggers.active.clone() else {
            self.triggers.groups.clear();
            self.triggers.flat_actions.clear();
            self.triggers.flat_row_ids.clear();
            self.triggers.scroll_child_indices.clear();
            self.triggers.active_idx = None;
            self.triggers.selection_pinned_by_user = false;
            return;
        };

        if !preserve_selection {
            self.triggers.selection_pinned_by_user = false;
        }
        let prev_selected_id = (preserve_selection && self.triggers.selection_pinned_by_user)
            .then(|| {
                self.triggers
                    .active_idx
                    .and_then(|ix| self.triggers.flat_row_ids.get(ix).cloned())
            })
            .flatten();

        let dir_bound = self.bound_workspace_dir().is_some();
        let groups = match active.kind {
            TriggerKind::Slash => self.build_slash_display_groups(&active.query, cx),
            TriggerKind::At => self.build_at_display_groups(&active.query, dir_bound, cx),
        };

        let mut flat_actions = Vec::new();
        let mut flat_row_ids = Vec::new();
        let mut strong_flags = Vec::new();
        let mut scroll_indices = Vec::new();
        let mut child_ix = usize::from(active.kind == TriggerKind::At && !dir_bound);
        for g in &groups {
            child_ix += 1;
            for row in &g.rows {
                flat_actions.push(row.action.clone());
                flat_row_ids.push(row.id_key.clone());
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
        let next_active = prev_selected_id
            .and_then(|id| flat_row_ids.iter().position(|r| r == &id))
            .or_else(|| initial_active_index(&effective_query, &strong_flags));

        self.triggers.groups = groups;
        self.triggers.flat_actions = flat_actions;
        self.triggers.flat_row_ids = flat_row_ids;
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
        let root_label = self
            .bound_workspace_dir()
            .and_then(|d| Path::new(d).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let ranked = rank_at_groups(&RankAtInput {
            raw_query,
            dir_bound,
            root_label: &root_label,
            cat_filter: self.triggers.cat_filter,
            file_results: &self.triggers.file_results,
            file_results_dir_prefix: self.triggers.file_results_dir_prefix.as_deref(),
            search_in_flight: self.triggers.search_in_flight,
            object_cache: self.triggers.object_cache.as_ref(),
        });

        ranked
            .into_iter()
            .map(|g| {
                let header = match &g.kind {
                    RankedAtGroupKind::Files => ch.triggers_group_files().to_owned(),
                    RankedAtGroupKind::InsideDir(dir) => ch.triggers_group_inside_dir(dir),
                    RankedAtGroupKind::ObjectsCatalog => ch.triggers_group_objects().to_owned(),
                    RankedAtGroupKind::ObjectGroup(grp) => object_group_header(*grp, cx),
                };
                let rows = g
                    .rows
                    .into_iter()
                    .map(|r| match r.kind {
                        RankedAtRowKind::File {
                            path,
                            line_start,
                            line_end,
                            bytes,
                        } => TriggerDisplayRow {
                            id_key: r.id_key,
                            glyph: UiIcon::FileCode,
                            http_method: None,
                            name: r.name,
                            highlight_indices: r.highlight_indices,
                            name_mono: true,
                            range_suffix: r.range_suffix,
                            secondary: r.secondary,
                            secondary_mono: true,
                            badge: ch.triggers_badge_file().to_owned(),
                            strong: r.strong,
                            action: TriggerRowAction::InsertChip(ComposerChipMeta::File {
                                path,
                                line_start,
                                line_end,
                                bytes,
                            }),
                        },
                        RankedAtRowKind::Folder { path } => TriggerDisplayRow {
                            id_key: r.id_key,
                            glyph: UiIcon::Folder,
                            http_method: None,
                            name: r.name,
                            highlight_indices: r.highlight_indices,
                            name_mono: true,
                            range_suffix: None,
                            secondary: r.secondary,
                            secondary_mono: true,
                            badge: ch.triggers_badge_folder().to_owned(),
                            strong: r.strong,
                            action: TriggerRowAction::Folder { path },
                        },
                        RankedAtRowKind::Category { group, count } => TriggerDisplayRow {
                            id_key: r.id_key,
                            glyph: object_group_icon(group),
                            http_method: None,
                            name: object_group_header(group, cx),
                            highlight_indices: Vec::new(),
                            name_mono: false,
                            range_suffix: None,
                            secondary: ch.triggers_cat_browse(count),
                            secondary_mono: false,
                            badge: format!("{count} ›"),
                            strong: r.strong,
                            action: TriggerRowAction::OpenCategory(group),
                        },
                        RankedAtRowKind::Object {
                            group,
                            http_method,
                            meta,
                        } => TriggerDisplayRow {
                            id_key: r.id_key,
                            glyph: object_group_icon(group),
                            name_mono: http_method.is_some(),
                            http_method,
                            name: r.name,
                            highlight_indices: r.highlight_indices,
                            range_suffix: None,
                            secondary: r.secondary,
                            secondary_mono: false,
                            badge: object_group_badge(group, cx),
                            strong: r.strong,
                            action: TriggerRowAction::InsertChip(meta),
                        },
                    })
                    .collect();
                TriggerDisplayGroup { header, rows }
            })
            .collect()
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

pub(super) fn object_group_header(group: SpanBayObjectGroup, cx: &App) -> String {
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
