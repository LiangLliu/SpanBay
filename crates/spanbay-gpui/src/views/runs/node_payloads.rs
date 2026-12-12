//! The selected node's sub-agent run inside the inspector: its tool-call chain (each call opens to
//! arguments, output, audit and file change), thinking, file changes, the command and request
//! side effects an undo does not revert, and its answer.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::agent::dto::{AgentRunTopology, ExecutionWave, TopologyToolStep};
use spanbay_desktop::state::{GraphNodeStatus, map_tool_status};

use crate::ui::{
    UiIcon, exit_code_badge, h_row, icon_xs, markdown_view, palette, section_heading,
    status_indicator, status_label, status_visual, status_word_color, to_hsla, v_col,
};

use super::modal::WorkflowMonitorModal;
use super::node_payloads_tools::{collapsible_text_block, render_tool_payload};
use super::status::format_elapsed_short;

/// Tool classes whose effects stay after an undo (commands, network calls, SpanBay writes).
const UNREVERTED_CLASSES: [&str; 3] = ["exec", "network", "span_bay_write"];

/// Every tool call of `topo` in order (a node does not delegate, so sub-agent waves are skipped).
fn tool_steps(topo: &AgentRunTopology) -> impl Iterator<Item = &TopologyToolStep> {
    topo.waves.iter().flat_map(|wave| match wave {
        ExecutionWave::SerialTool { tool, .. } => std::slice::from_ref(tool.as_ref()),
        ExecutionWave::ParallelTools { tools, .. } => tools.as_slice(),
        ExecutionWave::ParallelSubagents { .. } | ExecutionWave::SingleSubagent { .. } => &[],
    })
}

pub(super) fn render_run_detail(
    mut col: gpui_kit::Div,
    view: &WorkflowMonitorModal,
    topo: &AgentRunTopology,
    cx: &mut Context<WorkflowMonitorModal>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();

    let steps: Vec<&TopologyToolStep> = tool_steps(topo).collect();
    if !steps.is_empty() {
        let mut list = v_col().w_full().gap(px(5.0));
        for step in &steps {
            list = list.child(render_tool_accordion(view, step, cx));
        }
        col = col
            .child(section_heading(ch.board_node_calls(), cx))
            .child(list);
    }

    if let Some(reasoning) = &topo.reasoning_preview {
        col = col.child(collapsible_text_block(
            view,
            format!("reason-{}", topo.run.run_id),
            ch.board_node_thinking(),
            reasoning,
            false,
            false,
            cx,
        ));
    }

    // The run's own changes, from its tool calls (every status; the undo count is node-wide).
    let changes: Vec<(&str, &str, u32, u32)> = steps
        .iter()
        .filter_map(|step| {
            let id = step.file_change_id.as_deref()?;
            let path = step.file_path.as_deref().unwrap_or(step.summary.as_str());
            Some((id, path, step.file_added, step.file_removed))
        })
        .collect();
    if !changes.is_empty() {
        let mut list = v_col().w_full().gap(px(4.0));
        for (id, path, added, removed) in changes {
            let (cid, open_path) = (id.to_owned(), path.to_owned());
            list = list.child(
                h_row()
                    .id(SharedString::from(format!("wf-node-fc-{id}")))
                    .w_full()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface))
                    .cursor_pointer()
                    .hover(|s| s.bg(to_hsla(p.hover.composite_over(p.surface))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_change_diff(cid.clone(), open_path.clone(), cx);
                    }))
                    .child(icon_xs(UiIcon::FileDiff))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(SharedString::from(path.to_owned())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.ok))
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.bad))
                            .child(format!("−{removed}")),
                    ),
            );
        }
        col = col
            .child(section_heading(ch.board_node_files(), cx))
            .child(list);
    }

    let side_effects: Vec<&&TopologyToolStep> = steps
        .iter()
        .filter(|s| UNREVERTED_CLASSES.contains(&s.class.as_str()))
        .collect();
    if !side_effects.is_empty() {
        let mut list = v_col().w_full().gap(px(2.0));
        for step in side_effects {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .truncate()
                    .child(format!("· {} {}", step.name, step.summary)),
            );
        }
        col = col
            .child(section_heading(ch.board_node_side_effects(), cx))
            .child(list);
    }

    if let Some(answer) = topo.full_answer.as_deref().or(topo.last_answer.as_deref()) {
        col = col
            .child(section_heading(ch.monitor_child_report_heading(), cx))
            .child(
                div()
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(7.0))
                    .bg(to_hsla(p.sunken))
                    .child(markdown_view(
                        SharedString::from(format!("wf-node-ans-{}", topo.run.run_id)),
                        answer.to_owned(),
                    )),
            );
    }
    col
}

fn render_tool_accordion(
    view: &WorkflowMonitorModal,
    step: &TopologyToolStep,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let key = format!("tool-{}", step.call_id);
    let open = view.expanded_sections.contains(&key);
    let status = map_tool_status(&step.status);
    let (shape, tone) = status_visual(status);
    let show_word = !matches!(
        status,
        GraphNodeStatus::Running | GraphNodeStatus::Completed
    );
    let k_toggle = key.clone();

    let mut card = v_col()
        .w_full()
        .rounded(px(7.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .overflow_hidden()
        .child(
            h_row()
                .id(SharedString::from(format!("wf-acc-{}", step.call_id)))
                .w_full()
                .justify_between()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(to_hsla(p.hover.composite_over(p.surface))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_section(k_toggle.clone(), cx);
                }))
                .child(
                    h_row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .child(status_indicator(shape, cx))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(to_hsla(p.ink))
                                .child(SharedString::from(step.name.clone())),
                        )
                        .children((!step.summary.is_empty()).then(|| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.muted))
                                .truncate()
                                .child(SharedString::from(step.summary.clone()))
                        }))
                        .children(show_word.then(|| {
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(status_word_color(tone, cx))
                                .child(status_label(status, None, cx))
                        }))
                        .children(
                            step.exit_code
                                .filter(|c| *c != 0)
                                .map(|c| exit_code_badge(c, cx)),
                        ),
                )
                .child(
                    h_row()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .children(step.duration_ms.map(|ms| {
                            div()
                                .text_size(px(10.5))
                                .text_color(to_hsla(p.faint))
                                .child(SharedString::from(format_elapsed_short(ms)))
                        }))
                        .child(icon_xs(if open {
                            UiIcon::ChevronDown
                        } else {
                            UiIcon::ChevronRight
                        })),
                ),
        );

    if open {
        let inner = v_col()
            .w_full()
            .gap(px(6.0))
            .p(px(8.0))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)));
        card = card.child(render_tool_payload(inner, view, step, &key, cx));
    }
    card.into_any_element()
}
