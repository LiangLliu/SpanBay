//! The board modal's header (status, progress, concurrency, pause and resume), the interrupted
//! banner, the serial stages with their node graph (D-395) and the footer.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::model::agent::TaskNodeKind;
use spanbay_desktop::core::model::agent::board::{BoardStageStatus, BoardStatus, BoardTaskStatus};
use spanbay_desktop::state::{BoardStageView, NodeCardView, StageDisplay};

use crate::ui::{
    ScrollableElement as _, StatusShape, Tone, alert_banner, badge, btn_danger, btn_primary,
    btn_secondary, h_row, palette, progress_bar, status_indicator, status_word_color, to_hsla,
    track_test_bounds, v_col,
};

use super::modal::WorkflowMonitorModal;
use super::status::{
    board_status_badge, board_task_label, board_task_visual, format_elapsed_short,
    model_role_label, node_function_label,
};

pub fn render_board_header(
    view: &WorkflowMonitorModal,
    now: i64,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let mut row = h_row()
        .w_full()
        .flex_shrink_0()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(10.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)));
    let Some(modal) = view.boards.modal_view(now) else {
        return row
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.ink))
                    .child(ch.board_runs_title()),
            )
            .into_any_element();
    };
    let board = modal.board;
    let session_title = if view.session_title.trim().is_empty() {
        ch.header_new_chat()
    } else {
        view.session_title.as_str()
    };
    let stage_no = board
        .stages
        .iter()
        .position(|stage| stage.status != BoardStageStatus::Done)
        .map_or(board.stages.len(), |i| i + 1);
    row = row
        .child(
            v_col()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(ch.board_title(session_title)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .truncate()
                        .child(SharedString::from(board.title.clone())),
                ),
        )
        .child(board_status_badge(board.status, cx))
        .child(badge(
            ch.board_progress(stage_no, board.stages.len(), modal.done, modal.total),
            Tone::Accent,
            cx,
        ))
        .child(badge(
            ch.board_concurrency(modal.running, view.max_nodes),
            Tone::Neutral,
            cx,
        ))
        .child(div().flex_1());
    if let Some((tone, msg)) = &view.status_msg {
        row = row.child(
            div()
                .max_w(px(320.0))
                .text_xs()
                .text_color(status_word_color(*tone, cx))
                .truncate()
                .child(SharedString::from(msg.clone())),
        );
    }
    match board.status {
        BoardStatus::Running | BoardStatus::Attention => {
            row = row.child(
                btn_secondary("wf-board-pause", ch.board_pause())
                    .tooltip(ch.board_pause_hint())
                    .on_click(cx.listener(|this, _, _, cx| this.pause_board(cx))),
            );
        }
        BoardStatus::Paused | BoardStatus::Interrupted | BoardStatus::Error => {
            row = row.child(
                btn_primary("wf-board-resume", ch.board_resume())
                    .on_click(cx.listener(|this, _, _, cx| this.resume_board(cx))),
            );
        }
        BoardStatus::Done => {}
    }
    if board.status != BoardStatus::Done {
        row = row.child(
            btn_danger("wf-board-stop", ch.board_stop())
                .tooltip(ch.board_stop_hint())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop_confirm = true;
                    cx.notify();
                })),
        );
    }
    row.into_any_element()
}

pub fn render_board_footer(cx: &mut Context<WorkflowMonitorModal>) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(9.0))
        .bg(to_hsla(p.pane))
        .border_t_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(ch.board_foot()),
        )
        .child(
            btn_secondary("wf-foot-close", ch.monitor_close())
                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
        )
        .into_any_element()
}

pub fn render_board_body(
    view: &WorkflowMonitorModal,
    now: i64,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let Some(modal) = view.boards.modal_view(now) else {
        return div().into_any_element();
    };
    let mut col = v_col().w_full().gap(px(10.0)).px(px(18.0)).py(px(14.0));
    if modal.board.status == BoardStatus::Interrupted {
        col = col.child(alert_banner(
            Tone::Warning,
            ch.board_interrupted(),
            None,
            cx,
        ));
    }
    for (index, stage) in modal.stages.iter().enumerate() {
        col = col.child(render_stage(view, index, stage, cx));
    }
    div()
        .id("wf-board-scroll")
        .size_full()
        .bg(to_hsla(p.surface))
        .overflow_y_scrollbar()
        .child(col)
        .into_any_element()
}

fn render_stage(
    modal: &WorkflowMonitorModal,
    index: usize,
    view: &BoardStageView<'_>,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let stage = view.stage;
    let open = view.display == StageDisplay::Open;
    let shape = match stage.status {
        BoardStageStatus::Pending => StatusShape::Idle,
        BoardStageStatus::Running => StatusShape::Run,
        BoardStageStatus::Paused => StatusShape::Paused,
        BoardStageStatus::Error => StatusShape::Bad,
        BoardStageStatus::Done => StatusShape::Ok,
    };
    let note = match stage.status {
        BoardStageStatus::Done => ch.board_stage_done(stage.tasks.len()),
        BoardStageStatus::Pending => ch.board_stage_pending().to_owned(),
        _ => String::new(),
    };
    let stage_id = stage.id.clone();
    let head = h_row()
        .id(SharedString::from(format!("wf-stage-{}", stage.id)))
        .w_full()
        .gap(px(7.0))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_stage(&stage_id, cx)))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(if open { "▾" } else { "▸" }),
        )
        .child(status_indicator(shape, cx))
        .child(
            div()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .child(format!("{} · {}", ch.board_stage(index + 1), stage.title)),
        )
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(note)),
        );

    let mut block = v_col()
        .w_full()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(head);
    match view.display {
        StageDisplay::Collapsed => {}
        StageDisplay::Compact => {
            let titles: Vec<&str> = stage.tasks.iter().map(|t| t.title.as_str()).collect();
            block = block.child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.faint))
                    .truncate()
                    .child(SharedString::from(titles.join(" · "))),
            );
        }
        StageDisplay::Open => {
            let mut dag = h_row().w_full().items_start().gap(px(8.0)).flex_wrap();
            for (ci, column) in view.columns.iter().enumerate() {
                if ci > 0 {
                    dag = dag.child(div().pt(px(24.0)).text_color(to_hsla(p.faint)).child("→"));
                }
                let mut col = v_col().gap(px(8.0));
                for card in column {
                    col = col.child(render_node_card(modal, card, cx));
                }
                dag = dag.child(col);
            }
            block = block.child(dag);
        }
    }
    block.into_any_element()
}

fn render_node_card(
    modal: &WorkflowMonitorModal,
    card: &NodeCardView<'_>,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let task = card.task;
    let (shape, tone) = board_task_visual(task.status);
    let task_id = task.id.clone();
    let border = if card.selected {
        p.accent
    } else {
        p.line.composite_over(p.surface)
    };
    let key = format!("wf-node-{}", task.id);
    let node = v_col()
        .id(SharedString::from(key.clone()))
        .w(px(236.0))
        .gap(px(4.0))
        .p(px(9.0))
        .rounded(px(7.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(to_hsla(border))
        .cursor_pointer()
        .hover(|s| s.border_color(to_hsla(p.accent)))
        .on_click(cx.listener(move |this, _, _, cx| this.select_node(Some(task_id.clone()), cx)))
        .child(
            h_row()
                .gap(px(6.0))
                .child(status_indicator(shape, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(SharedString::from(task.title.clone())),
                )
                .children(
                    card.is_join
                        .then(|| badge(ch.board_join(), Tone::Neutral, cx)),
                ),
        )
        .child(
            h_row()
                .gap(px(5.0))
                .child(badge(
                    node_function_label(task.function, cx),
                    Tone::Neutral,
                    cx,
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(model_role_label(card.model_role, cx)),
                ),
        )
        .child(
            h_row()
                .gap(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(status_word_color(tone, cx))
                        .child(board_task_label(task.status, cx)),
                )
                .children(card.duration_ms.map(|ms| {
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.faint))
                        .child(format_elapsed_short(ms))
                }))
                .children((task.attempt > 1).then(|| {
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.faint))
                        .child(ch.board_node_attempt(task.attempt))
                }))
                .children((task.status == BoardTaskStatus::Running).then(|| {
                    div().flex_1().child(progress_bar(
                        SharedString::from(format!("wf-node-bar-{}", task.id)),
                        f32::from(task.progress),
                    ))
                })),
        )
        .children((!card.upstream.is_empty()).then(|| {
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(ch.board_deps(card.upstream.join(", ")))
        }))
        .children(card.write_wait.map(|wait| {
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(ch.board_node_write_wait(wait.node_title, wait.path))
        }))
        .children(modal.node_approval(&task.id).map(|approval| {
            let sid = modal.session_id.clone();
            div()
                .id(SharedString::from(format!("wf-node-gate-{}", task.id)))
                .text_xs()
                .text_color(to_hsla(p.warn))
                .truncate()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_chat_and_close(sid.clone(), cx);
                }))
                .child(format!(
                    "▲ {}",
                    ch.board_node_waiting_approval(&approval.tool)
                ))
        }))
        .children(
            (task.kind == Some(TaskNodeKind::Gate) && task.status == BoardTaskStatus::Running)
                .then(|| {
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.warn))
                        .truncate()
                        .child(format!("▲ {}", ch.board_node_waiting_confirm()))
                }),
        )
        .children(task.error.as_ref().map(|err| {
            div()
                .text_xs()
                .text_color(to_hsla(p.bad))
                .truncate()
                .child(SharedString::from(err.clone()))
        }));
    track_test_bounds(node, || key).into_any_element()
}
