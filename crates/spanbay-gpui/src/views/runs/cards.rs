//! The Runs module page: a header, then one card per chat with a board in four groups
//! (running, needs you & errors, paused, done), each with its empty line.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::model::agent::board::{BoardCardGroup, BoardSessionCard, BoardStatus};

use crate::ui::{
    ScrollableElement as _, Tone, badge, btn_primary, btn_secondary, h_row, palette,
    status_indicator, to_hsla, track_test_bounds, v_col,
};

use super::RunsView;
use super::status::{board_status_meta, board_task_visual, card_group_label, format_relative_age};

pub fn render_runs_page(view: &RunsView, cx: &mut Context<RunsView>) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let now = spanbay_desktop::core::time::now_ms();

    let header = h_row()
        .w_full()
        .flex_shrink_0()
        .gap(px(10.0))
        .px(px(18.0))
        .py(px(12.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .child(ch.board_runs_title()),
        )
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ch.board_runs_meta(view.boards.card_count())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(to_hsla(p.faint))
                .text_right()
                .truncate()
                .child(ch.board_runs_note()),
        );

    let mut list = v_col().w_full().gap(px(8.0)).px(px(18.0)).py(px(14.0));
    for group in view.boards.card_groups() {
        let heading_color = if group.group == BoardCardGroup::Attention {
            p.warn
        } else {
            p.muted
        };
        list = list.child(
            div()
                .pt(px(6.0))
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(heading_color))
                .child(format!(
                    "{} ({})",
                    card_group_label(group.group, cx),
                    group.cards.len()
                )),
        );
        if group.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.faint))
                    .child(ch.board_empty_group()),
            );
        }
        for card in &group.cards {
            list = list.child(render_card(card, now, cx));
        }
    }

    v_col()
        .size_full()
        .min_w_0()
        .bg(to_hsla(p.surface))
        .child(header)
        .child(
            div()
                .id("runs-cards-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(list),
        )
        .into_any_element()
}

fn render_card(card: &BoardSessionCard, now: i64, cx: &mut Context<RunsView>) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let (status_word, status_tone) = board_status_meta(card.status, cx);
    let stage = card
        .current_stage_ord
        .map_or(card.stage_count, |ord| ord.saturating_add(1));
    let progress = ch.board_progress(stage, card.stage_count, card.done, card.total);
    let line = if card.status == BoardStatus::Interrupted {
        ch.board_interrupted().to_owned()
    } else {
        card.current_stage_title.as_ref().map_or_else(
            || card.board_title.clone(),
            |title| format!("{} · {title}", ch.board_stage(stage)),
        )
    };
    let title = if card.session_title.trim().is_empty() {
        ch.header_new_chat().to_owned()
    } else {
        card.session_title.clone()
    };
    // One group of status dots per stage, in node order (the prototype's mini board).
    let mut stage_dots = h_row().gap(px(8.0)).flex_wrap();
    for statuses in &card.stages {
        let mut group = h_row()
            .gap(px(3.0))
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(4.0));
        group = group.bg(to_hsla(p.sunken));
        for status in statuses {
            group = group.child(status_indicator(board_task_visual(*status).0, cx));
        }
        stage_dots = stage_dots.child(group);
    }
    let open_sid = card.session_id.clone();
    let (open_title, board_title) = (title.clone(), title.clone());
    let chat_sid = card.session_id.clone();
    let board_sid = card.session_id.clone();

    let key = format!("runs-card-{}", card.session_id);
    let row = h_row()
        .id(SharedString::from(key.clone()))
        .w_full()
        .gap(px(12.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .cursor_pointer()
        .hover(|s| s.border_color(to_hsla(p.accent)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_board(open_sid.clone(), open_title.clone(), cx)
        }))
        .child(
            v_col()
                .flex_1()
                .min_w_0()
                .gap(px(5.0))
                .child(
                    h_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.ink))
                                .truncate()
                                .child(SharedString::from(title)),
                        )
                        .child(badge(status_word, status_tone, cx))
                        .child(badge(progress, Tone::Accent, cx))
                        .children((card.running > 0).then(|| {
                            badge(
                                ch.board_concurrency(card.running, card.concurrency),
                                Tone::Neutral,
                                cx,
                            )
                        }))
                        .children(
                            (card.waiting > 0)
                                .then(|| badge(ch.board_waiting(card.waiting), Tone::Warning, cx)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.ink_2))
                        .truncate()
                        .child(SharedString::from(line)),
                )
                .child(stage_dots)
                .child(
                    h_row()
                        .gap(px(10.0))
                        .text_xs()
                        .text_color(to_hsla(p.faint))
                        .children(card.workspace_dir.as_ref().map(|dir| {
                            div()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(dir.clone()))
                        }))
                        .child(format_relative_age(card.updated_at_ms, now, cx)),
                ),
        )
        .child(
            h_row()
                .flex_shrink_0()
                .gap(px(6.0))
                .child(
                    btn_secondary(
                        SharedString::from(format!("runs-open-chat-{}", card.session_id)),
                        ch.board_open_chat(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_chat_session(chat_sid.clone(), cx);
                    })),
                )
                .child(
                    btn_primary(
                        SharedString::from(format!("runs-open-board-{}", card.session_id)),
                        ch.board_open_board(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_board(board_sid.clone(), board_title.clone(), cx);
                    })),
                ),
        );
    track_test_bounds(row, || key).into_any_element()
}
