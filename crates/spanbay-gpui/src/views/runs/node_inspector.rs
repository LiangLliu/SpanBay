//! The node inspector (`节点详情`): one node and the sub-agent run that executes it, its upstream
//! input, the run's detail ([`super::node_payloads`]) and the node controls (stop, steer, retry,
//! undo and retry, skip), which act on this node alone.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use spanbay_desktop::core::model::agent::TaskNodeKind;
use spanbay_desktop::core::model::agent::board::BoardTaskStatus;

use crate::ui::{
    ScrollableElement as _, Tone, UiIcon, alert_banner, badge, btn_danger, btn_ghost, btn_icon,
    btn_primary, btn_secondary, h_row, icon_xs, palette, progress_bar, section_heading,
    status_indicator, status_word_color, text_input, to_hsla, track_test_bounds, v_col,
};

use super::modal::WorkflowMonitorModal;
use super::modal_io::{can_retry, can_skip};
use super::node_payloads::render_run_detail;
use super::node_payloads_tools::collapsible_text_block;
use super::status::{
    board_task_label, board_task_visual, format_elapsed_short, format_model_short,
    model_role_label, node_function_label,
};

pub fn render_node_inspector(
    view: &WorkflowMonitorModal,
    now: i64,
    _window: &mut Window,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let frame = v_col()
        .size_full()
        .bg(to_hsla(p.pane))
        .border_l_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)));
    let Some(card) = view.boards.modal_view(now).and_then(|m| m.selected) else {
        return frame
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(ch.board_select_hint()),
            )
            .into_any_element();
    };
    let task = card.task;
    let (shape, tone) = board_task_visual(task.status);
    let run_id = view.node_runs.get(&task.id).cloned();
    let detail = view
        .node_detail
        .as_ref()
        .filter(|d| run_id.as_deref() == Some(d.run.run_id.as_str()));

    let header = h_row()
        .w_full()
        .flex_shrink_0()
        .gap(px(8.0))
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(SharedString::from(task.title.clone())),
        )
        .child(
            btn_icon("wf-insp-close", UiIcon::Close)
                .tooltip(ch.graph_inspector_close())
                .on_click(cx.listener(|this, _, _, cx| this.select_node(None, cx))),
        );

    let kv = |label: &'static str, value: AnyElement| {
        h_row()
            .w_full()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(value))
    };
    let text = |s: String| {
        div()
            .text_xs()
            .text_color(to_hsla(p.ink_2))
            .truncate()
            .child(SharedString::from(s))
            .into_any_element()
    };
    let model = detail.map_or_else(
        || "—".to_owned(),
        |d| format_model_short(&d.run.model_label),
    );
    let duration = card
        .duration_ms
        .map_or_else(|| "—".to_owned(), format_elapsed_short);

    let mut body = v_col()
        .w_full()
        .gap(px(10.0))
        .p(px(14.0))
        .child(
            h_row()
                .w_full()
                .gap(px(5.0))
                .flex_wrap()
                .child(status_indicator(shape, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(status_word_color(tone, cx))
                        .child(board_task_label(task.status, cx)),
                )
                .child(badge(
                    node_function_label(task.function, cx),
                    Tone::Neutral,
                    cx,
                ))
                .child(badge(
                    model_role_label(card.model_role, cx),
                    Tone::Accent,
                    cx,
                ))
                .children(
                    (task.attempt > 1)
                        .then(|| badge(ch.board_node_attempt(task.attempt), Tone::Warning, cx)),
                ),
        )
        .child(
            v_col()
                .w_full()
                .gap(px(5.0))
                .p(px(10.0))
                .rounded(px(7.0))
                .bg(to_hsla(p.surface))
                .child(kv(
                    ch.board_node_owner(),
                    text(ch.board_node_owner_value(&task.key)),
                ))
                .child(kv(ch.board_node_model(), text(model)))
                .child(kv(ch.board_node_duration(), text(duration)))
                .child(kv(
                    ch.board_node_progress(),
                    progress_bar(
                        SharedString::from(format!("wf-insp-bar-{}", task.id)),
                        f32::from(task.progress),
                    )
                    .into_any_element(),
                )),
        );

    if let Some(approval) = detail.and_then(|d| d.pending_approval.as_ref()) {
        let sid = view.session_id.clone();
        body = body.child(
            v_col()
                .w_full()
                .gap(px(6.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.warn_soft))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.warn))
                        .child(ch.board_node_waiting_approval(&approval.tool)),
                )
                .child(
                    btn_primary("wf-insp-gate", ch.board_node_go_gate())
                        .icon(icon_xs(UiIcon::ExternalLink))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_chat_and_close(sid.clone(), cx);
                        })),
                ),
        );
    }
    if task.kind == Some(TaskNodeKind::Gate) && task.status == BoardTaskStatus::Running {
        let (confirm_id, reject_id) = (task.id.clone(), task.id.clone());
        body = body.child(
            v_col()
                .w_full()
                .gap(px(6.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.warn_soft))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.warn))
                        .child(ch.board_node_waiting_confirm()),
                )
                .child(
                    h_row()
                        .gap(px(6.0))
                        .child(
                            btn_secondary("wf-node-reject", ch.board_node_reject()).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm_node(reject_id.clone(), false, cx);
                                }),
                            ),
                        )
                        .child(
                            btn_primary("wf-node-confirm", ch.board_node_confirm()).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm_node(confirm_id.clone(), true, cx);
                                }),
                            ),
                        ),
                ),
        );
    }
    if let Some(err) = &task.error {
        body = body.child(alert_banner(
            Tone::Danger,
            format!("{} · {err}", ch.board_node_error()),
            None,
            cx,
        ));
    }
    if !task.brief.is_empty() {
        body = body.child(collapsible_text_block(
            view,
            format!("brief-{}", task.id),
            ch.graph_inspector_brief(),
            &task.brief,
            false,
            false,
            cx,
        ));
    }
    let input: Vec<String> = view
        .boards
        .open_board()
        .into_iter()
        .flat_map(|open| &open.board.stages)
        .filter(|stage| stage.id == task.stage_id)
        .flat_map(|stage| &stage.tasks)
        .filter(|up| task.depends_on.contains(&up.key))
        .filter_map(|up| {
            up.output_summary
                .as_ref()
                .map(|out| format!("{}: {out}", up.title))
        })
        .collect();
    if !input.is_empty() {
        body = body.child(collapsible_text_block(
            view,
            format!("input-{}", task.id),
            ch.board_node_input(),
            &input.join("\n\n"),
            true,
            false,
            cx,
        ));
    }
    if let Some(out) = &task.output_summary {
        body = body
            .child(section_heading(ch.board_node_output(), cx))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.ink_2))
                    .child(SharedString::from(out.clone())),
            );
    }
    if let Some(d) = detail {
        body = render_run_detail(body, view, d, cx);
    }
    body = body.child(render_controls(
        view,
        task.id.clone(),
        task.status,
        run_id,
        cx,
    ));

    frame
        .child(header)
        .child(
            div()
                .id("wf-node-insp-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(body),
        )
        .into_any_element()
}

fn render_controls(
    view: &WorkflowMonitorModal,
    task_id: String,
    status: BoardTaskStatus,
    run_id: Option<String>,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let mut col = v_col()
        .w_full()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(7.0))
        .bg(to_hsla(p.surface));
    if let Some(rid) = run_id.clone() {
        col = col.child(
            btn_ghost("wf-insp-calls", ch.board_node_view_calls())
                .icon(icon_xs(UiIcon::Usage))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_usage_and_close(rid.clone(), cx);
                })),
        );
    }
    if status == BoardTaskStatus::Running {
        let (steer_id, stop_id) = (task_id.clone(), task_id.clone());
        col = col
            .child(
                h_row()
                    .w_full()
                    .gap(px(6.0))
                    .child(div().flex_1().child(text_input(&view.steer_input)))
                    .children(run_id.is_some().then(|| {
                        btn_secondary("wf-node-steer", ch.board_node_steer()).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.steer_node(&steer_id, window, cx);
                            },
                        ))
                    })),
            )
            .child(
                btn_danger("wf-node-stop", ch.board_node_stop()).on_click(
                    cx.listener(move |this, _, _, cx| this.stop_node(stop_id.clone(), cx)),
                ),
            );
    }
    if can_retry(status) {
        let (retry_id, undo_id) = (task_id.clone(), task_id.clone());
        let changes = view.node_pending_changes.len();
        col = col.child(
            h_row()
                .w_full()
                .gap(px(6.0))
                .child(div().flex_1().child(text_input(&view.retry_input)))
                .child(
                    btn_primary("wf-node-retry", ch.board_node_retry()).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.retry_node(retry_id.clone(), false, window, cx);
                        },
                    )),
                ),
        );
        if changes > 0 {
            col = col
                .child(
                    btn_secondary("wf-node-undo-retry", ch.board_node_undo_retry()).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.retry_node(undo_id.clone(), true, window, cx);
                        }),
                    ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(ch.board_node_undo_note(changes)),
                );
        }
    }
    if can_skip(status) {
        let skip = div().child(
            btn_ghost("wf-node-skip", ch.board_node_skip())
                .on_click(cx.listener(move |this, _, _, cx| this.skip_node(task_id.clone(), cx))),
        );
        col = col.child(track_test_bounds(skip, || "wf-node-skip".to_owned()));
    }
    col.into_any_element()
}
