//! The run board's two confirm cards in the chat gate area (D-394, D-396): replacing the chat's
//! board with a new one, and a proposed change to it. Both are question gates whose option 1
//! confirms and option 2 keeps the board (the replace gate's option 3 keeps it and asks for a
//! change instead); anything else (skip, steer, timeout) keeps it too.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use spanbay_desktop::core::model::agent::board::BoardGate;
use spanbay_desktop::core::model::agent::{HumanGateBody, HumanGateDto};
use spanbay_desktop::shortcuts::contexts;

use crate::app::actions::{SkipGate, SubmitGate};
use crate::ui::{
    StatusShape, Tone, badge, btn_danger, btn_primary, btn_secondary, h_row, palette,
    status_indicator, to_hsla, track_test_bounds, v_col,
};

use super::ChatView;
use super::gates::render_human_gate;

/// Option numbers of a board gate.
const CONFIRM: u8 = 1;
const KEEP: u8 = 2;
/// The replace gate's third option: keep the old board and send the new work as a change.
const AS_CHANGE: u8 = 3;

impl ChatView {
    /// Answers board gate `call_id` of `run_id` with option `choice` (1 confirm, 2 keep, 3 replace
    /// gate only: treat the new task as a change).
    pub fn answer_board_gate(
        &mut self,
        run_id: String,
        call_id: String,
        choice: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The card has no free-text answer; a stale one would turn the answer into "Other".
        self.question_other_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.question_other_inputs.remove(&call_id);
        self.question_draft_choices
            .insert(call_id.clone(), vec![choice]);
        self.answer_question(run_id, call_id, false, window, cx);
    }
}

/// One open gate of the dock: a board gate's confirm card, else the generic gate card.
pub fn render_gate(
    view: &ChatView,
    run_id: &str,
    gate: &HumanGateDto,
    first: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    match &gate.body {
        HumanGateBody::Question {
            board: Some(board), ..
        } => render_board_gate(view, run_id, gate, board, first, cx),
        _ => render_human_gate(view, run_id, gate, first, cx).into_any_element(),
    }
}

fn render_board_gate(
    view: &ChatView,
    run_id: &str,
    gate: &HumanGateDto,
    board: &BoardGate,
    first: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let replace = matches!(board, BoardGate::Replace { .. });
    let (r_yes, c_yes) = (run_id.to_owned(), gate.call_id.clone());
    let (r_no, c_no) = (run_id.to_owned(), gate.call_id.clone());

    let title = match board {
        BoardGate::Replace { done, total } => ch.board_gate_over_title(done, total),
        BoardGate::Change { .. } => ch.board_gate_change_title().to_owned(),
    };
    let mut body = v_col().gap(px(5.0));
    match board {
        BoardGate::Replace { .. } => {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.ink_2))
                    .child(ch.board_gate_over_body()),
            );
        }
        BoardGate::Change {
            kept_done_stages,
            added,
            edited,
            rework,
            dropped,
        } => {
            if *kept_done_stages > 0 {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.ok))
                        .child(format!("✓ {}", ch.board_gate_change_keep(kept_done_stages))),
                );
            }
            // New nodes name their stage in the user's language.
            let added: Vec<String> = added
                .iter()
                .map(|node| format!("{} · {}", ch.board_stage(node.stage), node.title))
                .collect();
            let groups = [
                (ch.board_gate_change_add(), Tone::Success, &added),
                (ch.board_gate_change_edit(), Tone::Accent, edited),
                (ch.board_gate_change_rework(), Tone::Warning, rework),
                (ch.board_gate_change_drop(), Tone::Neutral, dropped),
            ];
            for (label, tone, titles) in groups {
                for title in titles {
                    body = body.child(
                        h_row().gap(px(6.0)).child(badge(label, tone, cx)).child(
                            div()
                                .min_w_0()
                                .text_xs()
                                .text_color(to_hsla(p.ink_2))
                                .truncate()
                                .child(SharedString::from(title.clone())),
                        ),
                    );
                }
            }
        }
    }

    let (keep_label, confirm_label) = if replace {
        (ch.board_gate_over_cancel(), ch.board_gate_over_confirm())
    } else {
        (ch.board_gate_change_reject(), ch.board_gate_change_apply())
    };
    let keep_btn = btn_secondary(
        SharedString::from(format!("board-gate-keep-{}", gate.call_id)),
        keep_label,
    )
    .on_click(cx.listener(move |this, _, window, cx| {
        this.answer_board_gate(r_no.clone(), c_no.clone(), KEEP, window, cx);
    }));
    let as_change_btn = replace.then(|| {
        let (r_ch, c_ch) = (run_id.to_owned(), gate.call_id.clone());
        btn_secondary(
            SharedString::from(format!("board-gate-change-{}", gate.call_id)),
            ch.board_gate_over_change(),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.answer_board_gate(r_ch.clone(), c_ch.clone(), AS_CHANGE, window, cx);
        }))
    });
    let confirm_id = SharedString::from(format!("board-gate-confirm-{}", gate.call_id));
    let confirm_click = cx.listener(move |this, _, window, cx| {
        this.answer_board_gate(r_yes.clone(), c_yes.clone(), CONFIRM, window, cx);
    });
    let confirm_btn = if replace {
        btn_danger(confirm_id, confirm_label).on_click(confirm_click)
    } else {
        btn_primary(confirm_id, confirm_label).on_click(confirm_click)
    };

    let mut card = v_col().w_full();
    if first {
        let (r_act, c_act) = (run_id.to_owned(), gate.call_id.clone());
        let (r_skip, c_skip) = (run_id.to_owned(), gate.call_id.clone());
        card = card
            .key_context(contexts::CHAT_GATE_CARD)
            .track_focus(&view.gate_focus)
            .on_action(cx.listener(move |this, _: &SubmitGate, window, cx| {
                if this.active_modal.is_some() {
                    cx.propagate();
                    return;
                }
                this.answer_board_gate(r_act.clone(), c_act.clone(), CONFIRM, window, cx);
            }))
            .on_action(cx.listener(move |this, _: &SkipGate, window, cx| {
                if this.active_modal.is_some() {
                    this.dismiss_modal_if_open(cx);
                    return;
                }
                this.answer_board_gate(r_skip.clone(), c_skip.clone(), KEEP, window, cx);
            }));
    }
    card.child(
        v_col()
            .p(px(12.0))
            .gap(px(8.0))
            .child(
                h_row()
                    .gap(px(6.0))
                    .child(status_indicator(StatusShape::Warn, cx))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(title)),
                    ),
            )
            .child(body)
            .child(
                h_row()
                    .w_full()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .child(ch.board_foot()),
                    )
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .children(as_change_btn.map(|btn| {
                                track_test_bounds(div().child(btn), || {
                                    format!("board-gate-change-{}", gate.call_id)
                                })
                            }))
                            .child(track_test_bounds(div().child(keep_btn), || {
                                format!("board-gate-keep-{}", gate.call_id)
                            }))
                            .child(track_test_bounds(div().child(confirm_btn), || {
                                format!("board-gate-confirm-{}", gate.call_id)
                            })),
                    ),
            ),
    )
    .into_any_element()
}
