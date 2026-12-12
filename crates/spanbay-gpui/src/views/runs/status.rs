//! Shared status words and formatting for the run board (`RunsView`, `WorkflowMonitorModal`) and
//! the chat's run rows: node and board states, node functions and model roles, elapsed time,
//! token counts and relative ages.

use gpui_kit::{App, Div, ParentElement as _, Styled as _, div, px};
use spanbay_desktop::core::model::agent::board::{BoardCardGroup, BoardStatus, BoardTaskStatus};
use spanbay_desktop::core::model::agent::{
    AgentModelRole, FileChangeStatus, NodeFunction, SubagentRole,
};

use crate::ui::{StatusShape, Tone, h_row, status_indicator, status_word_color};

/// Shape and word tone of a node state; each of the eight has its own shape except skipped and
/// cancelled, which share the stopped square (D-395).
#[must_use]
pub const fn board_task_visual(status: BoardTaskStatus) -> (StatusShape, Tone) {
    match status {
        BoardTaskStatus::Pending => (StatusShape::Idle, Tone::Neutral),
        BoardTaskStatus::Running => (StatusShape::Run, Tone::Neutral),
        BoardTaskStatus::Done => (StatusShape::Ok, Tone::Neutral),
        BoardTaskStatus::Paused => (StatusShape::Paused, Tone::Neutral),
        BoardTaskStatus::Blocked => (StatusShape::Warn, Tone::Warning),
        BoardTaskStatus::Failed => (StatusShape::Bad, Tone::Danger),
        BoardTaskStatus::Skipped | BoardTaskStatus::Cancelled => {
            (StatusShape::Stopped, Tone::Neutral)
        }
    }
}

/// Localized word of a node state.
#[must_use]
pub fn board_task_label(status: BoardTaskStatus, cx: &App) -> &'static str {
    let ch = crate::ui::tr(cx).chat();
    match status {
        BoardTaskStatus::Pending => ch.board_node_pending(),
        BoardTaskStatus::Running => ch.board_node_running(),
        BoardTaskStatus::Done => ch.board_node_done(),
        BoardTaskStatus::Paused => ch.board_node_paused(),
        BoardTaskStatus::Blocked => ch.board_node_blocked(),
        BoardTaskStatus::Failed => ch.board_node_failed(),
        BoardTaskStatus::Skipped => ch.board_node_skipped(),
        BoardTaskStatus::Cancelled => ch.board_node_cancelled(),
    }
}

/// Shape, word tone and localized word of a board state (design §2.2: only warnings and
/// failures are tinted; done reads in the secondary text color).
#[must_use]
pub fn board_status_meta(status: BoardStatus, cx: &App) -> (StatusShape, Tone, &'static str) {
    let ch = crate::ui::tr(cx).chat();
    match status {
        BoardStatus::Running => (StatusShape::Run, Tone::Neutral, ch.board_st_running()),
        BoardStatus::Paused => (StatusShape::Paused, Tone::Neutral, ch.board_st_paused()),
        BoardStatus::Attention => (StatusShape::Warn, Tone::Warning, ch.board_st_attention()),
        BoardStatus::Error => (StatusShape::Bad, Tone::Danger, ch.board_st_failed()),
        BoardStatus::Done => (StatusShape::Ok, Tone::Neutral, ch.board_st_done()),
        BoardStatus::Interrupted => (StatusShape::Warn, Tone::Warning, ch.board_st_interrupted()),
    }
}

/// Indicator plus word of a board state, drawn like `status_badge`.
#[must_use]
pub fn board_status_badge(status: BoardStatus, cx: &App) -> Div {
    let (shape, tone, word) = board_status_meta(status, cx);
    h_row()
        .gap(px(5.0))
        .flex_shrink_0()
        .child(status_indicator(shape, cx))
        .child(
            div()
                .text_xs()
                .text_color(status_word_color(tone, cx))
                .child(word),
        )
}

/// Localized heading of a Runs module group.
#[must_use]
pub fn card_group_label(group: BoardCardGroup, cx: &App) -> &'static str {
    let ch = crate::ui::tr(cx).chat();
    match group {
        BoardCardGroup::Running => ch.board_group_running(),
        BoardCardGroup::Attention => ch.board_group_attention(),
        BoardCardGroup::Paused => ch.board_group_paused(),
        BoardCardGroup::Done => ch.board_group_done(),
    }
}

/// Localized name of a node function (the settings page's words).
#[must_use]
pub fn node_function_label(function: NodeFunction, cx: &App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match function {
        NodeFunction::Planner => s.sub_fn_planner(),
        NodeFunction::Researcher => s.sub_fn_researcher(),
        NodeFunction::Implementer => s.sub_fn_implementer(),
        NodeFunction::Reviewer => s.sub_fn_reviewer(),
        NodeFunction::Tester => s.sub_fn_tester(),
        NodeFunction::Docs => s.sub_fn_docs(),
    }
}

/// Localized name of a model role (the settings page's words).
#[must_use]
pub fn model_role_label(role: AgentModelRole, cx: &App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match role {
        AgentModelRole::Fast => s.agent_roles_fast(),
        AgentModelRole::Deep => s.agent_roles_deep(),
        AgentModelRole::Vision => s.agent_roles_vision(),
        AgentModelRole::Task => s.agent_roles_task(),
        AgentModelRole::Image => s.agent_roles_image(),
        AgentModelRole::Pdf => s.agent_roles_pdf(),
        AgentModelRole::Small => s.agent_roles_small(),
    }
}

/// Localized label for a sub-agent role (`Fast` / `Deep` / `Vision`).
#[must_use]
pub fn subagent_role_label(role: SubagentRole, cx: &App) -> &'static str {
    let ch = crate::ui::tr(cx).chat();
    match role {
        SubagentRole::Fast => ch.monitor_role_fast(),
        SubagentRole::Deep => ch.monitor_role_deep(),
        SubagentRole::Vision => ch.monitor_role_vision(),
    }
}

/// Localized label for a sub-agent kind (`explore` / `general`).
#[must_use]
pub fn subagent_kind_label(kind: &str, cx: &App) -> &'static str {
    let ch = crate::ui::tr(cx).chat();
    if kind.eq_ignore_ascii_case("explore") {
        ch.monitor_kind_explore()
    } else {
        ch.monitor_kind_general()
    }
}

/// Localized label for a [`FileChangeStatus`].
#[must_use]
pub fn file_change_status_label(status: FileChangeStatus, cx: &App) -> &'static str {
    let cm = crate::ui::tr(cx).common();
    match status {
        FileChangeStatus::Pending => cm.change_pending(),
        FileChangeStatus::Kept => cm.change_kept(),
        FileChangeStatus::Undone => cm.change_undone(),
        FileChangeStatus::Conflict => cm.change_conflict(),
        FileChangeStatus::Applying => cm.change_applying(),
    }
}

/// Formats an elapsed duration in milliseconds into compact human-readable form.
#[must_use]
pub fn format_elapsed_short(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else if ms < 3_600_000 {
        let secs = ms / 1_000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        let mins = ms / 60_000;
        format!("{}h {:02}m", mins / 60, mins % 60)
    }
}

/// Formats a compact token count (e.g. `142.8k`, `1.2M`, `850`).
#[must_use]
pub fn format_tokens_compact(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Formats a compact relative age label (`now`, `5m`, `3h`, `2d`).
#[must_use]
pub fn format_relative_age(ts_ms: i64, now_ms: i64, cx: &App) -> String {
    let ch = crate::ui::tr(cx).chat();
    let diff_s = now_ms.saturating_sub(ts_ms).max(0) / 1_000;
    if diff_s < 60 {
        ch.sidebar_now().to_owned()
    } else if diff_s < 3_600 {
        ch.sidebar_m(diff_s / 60)
    } else if diff_s < 86_400 {
        ch.sidebar_h(diff_s / 3_600)
    } else {
        ch.sidebar_d(diff_s / 86_400)
    }
}

/// Formats a raw `provider_id/model_id` string concisely when no display map is needed.
#[must_use]
pub fn format_model_short(raw: &str) -> String {
    raw.split_once('/')
        .map_or_else(|| raw.to_owned(), |(_, m)| m.to_owned())
}
