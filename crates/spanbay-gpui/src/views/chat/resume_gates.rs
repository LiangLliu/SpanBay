//! Restored gate card renderer (`Approval`, `Cost`, `Question`, `Plan`, `BoardNode`), keyed
//! uniquely by `(run_id, gate_id)` so answers always bind to the exact gate that asked.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use spanbay_desktop::core::agent::approvals::ApprovalAnswer;
use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
use spanbay_desktop::core::app::RestoredAnswer;
use spanbay_desktop::core::model::agent::resume::{PendingGate, PendingGateKind};
use spanbay_desktop::core::model::agent::{
    ApprovalDecision, ApprovalScope, HumanGateBody, HumanGateDto,
};
use spanbay_desktop::core::model::settings::ToolApproval;

use crate::ui::{
    ScrollableElement as _, btn_ghost, btn_primary, btn_secondary, choice_chip, h_row,
    markdown_view, palette, text_input, to_hsla, track_test_bounds, v_col,
};

use super::ChatView;
use super::gates_extra::board_draft_preview;
use super::metrics::{format_money, format_tokens_int};
use super::resume_ui::tracked;

#[derive(Clone, Copy)]
enum BtnStyle {
    Primary,
    Secondary,
    Ghost,
}

fn gate_el_id(run_id: &str, gate_id: &str, suffix: &str) -> SharedString {
    SharedString::from(format!("kept-{run_id}-{gate_id}-{suffix}"))
}

fn answer_button(
    gate: &PendingGate,
    suffix: &str,
    label: &'static str,
    style: BtnStyle,
    answer: RestoredAnswer,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let id = gate_el_id(&gate.run_id, &gate.gate_id, suffix);
    let (run_id, gate_id) = (gate.run_id.clone(), gate.gate_id.clone());
    let click = cx.listener(move |this, _, _, cx| {
        this.answer_kept_gate(run_id.clone(), gate_id.clone(), answer.clone(), cx);
    });
    let btn = match style {
        BtnStyle::Primary => btn_primary(id.clone(), label).on_click(click),
        BtnStyle::Secondary => btn_secondary(id.clone(), label).on_click(click),
        BtnStyle::Ghost => btn_ghost(id.clone(), label).on_click(click),
    };
    tracked(&id, btn)
}

fn cost_gate_line(gate: &PendingGate, cx: &Context<ChatView>) -> String {
    let ch = crate::ui::tr(cx).chat();
    let base = ch.run_status_waiting_cost();
    let Some(spent) = gate
        .payload
        .get("spent")
        .and_then(serde_json::Value::as_i64)
    else {
        return base.to_owned();
    };
    let Some(cap) = gate.payload.get("cap").and_then(serde_json::Value::as_i64) else {
        return base.to_owned();
    };
    match gate
        .payload
        .get("currency")
        .and_then(serde_json::Value::as_str)
    {
        Some(currency) => format!(
            "{base} · {} / {}",
            format_money(spent, currency),
            format_money(cap, currency)
        ),
        None => {
            let s = format_tokens_int(u64::try_from(spent).unwrap_or(0));
            let c = format_tokens_int(u64::try_from(cap).unwrap_or(0));
            format!("{base} · {}", ch.cost_tokens_used(s, c))
        }
    }
}

/// One gate kept from before the restart: what it asks and the controls bound to `(run_id, gate_id)`.
pub(super) fn render_kept_gate(
    view: &ChatView,
    gate: &PendingGate,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let ch = crate::ui::tr(cx).chat();
    let p = palette(cx);
    let key = (gate.run_id.clone(), gate.gate_id.clone());
    let id = |suffix: &str| gate_el_id(&gate.run_id, &gate.gate_id, suffix);
    let card = serde_json::from_value::<HumanGateDto>(gate.payload.clone()).ok();

    let mut body = v_col().w_full().gap(px(6.0));
    let mut actions = h_row().gap(px(6.0)).flex_wrap();

    match gate.kind {
        PendingGateKind::Approval => {
            let summary = serde_json::from_value::<PendingApprovalSummary>(gate.payload.clone())
                .map(|s| s.summary)
                .unwrap_or_default();
            body = body.child(
                div()
                    .text_color(to_hsla(p.ink))
                    .child(SharedString::from(summary)),
            );
            let once = |decision| {
                RestoredAnswer::Approval(ApprovalAnswer {
                    decision,
                    scope: ApprovalScope::Once,
                    message: None,
                    edited_arguments: None,
                })
            };
            actions = actions
                .child(answer_button(
                    gate,
                    "allow",
                    ch.resume_allow_once(),
                    BtnStyle::Secondary,
                    once(ApprovalDecision::Allow),
                    cx,
                ))
                .child(answer_button(
                    gate,
                    "deny",
                    ch.resume_deny(),
                    BtnStyle::Secondary,
                    once(ApprovalDecision::Deny),
                    cx,
                ));
        }
        PendingGateKind::Cost => {
            body = body.child(
                div()
                    .text_color(to_hsla(p.ink))
                    .child(SharedString::from(cost_gate_line(gate, cx))),
            );
            actions = actions
                .child(answer_button(
                    gate,
                    "stop",
                    ch.resume_cost_stop(),
                    BtnStyle::Secondary,
                    RestoredAnswer::Cost { proceed: false },
                    cx,
                ))
                .child(answer_button(
                    gate,
                    "go",
                    ch.resume_continue(),
                    BtnStyle::Primary,
                    RestoredAnswer::Cost { proceed: true },
                    cx,
                ));
        }
        PendingGateKind::Question => {
            if let Some(HumanGateBody::Question {
                question,
                options,
                multi,
                ..
            }) = card.map(|c| c.body)
            {
                let selected = view
                    .restored_question_choices
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let mut opts = v_col().w_full().gap(px(5.0));
                for (opt, idx) in options.into_iter().zip(1_u8..) {
                    let chip_key = key.clone();
                    let chip_id = id(&format!("q{idx}"));
                    opts = opts.child(
                        h_row()
                            .gap(px(8.0))
                            .child(tracked(
                                &chip_id,
                                choice_chip(
                                    chip_id.clone(),
                                    format!("{idx}. {}", opt.label),
                                    selected.contains(&idx),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.toggle_restored_question_choice(
                                            chip_key.clone(),
                                            idx,
                                            multi,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            ))
                            .children(opt.detail.map(|detail| {
                                div()
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .truncate()
                                    .child(detail)
                            })),
                    );
                }
                body = body
                    .child(
                        div()
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(question)),
                    )
                    .child(opts);
            }
            if let Some(other) = view.restored_gate_inputs.get(&key) {
                body = body.child(text_input(&other.input));
            }
            let (r_skip, g_skip) = (gate.run_id.clone(), gate.gate_id.clone());
            let (r_sub, g_sub) = (gate.run_id.clone(), gate.gate_id.clone());
            let (skip_id, sub_id) = (id("skip"), id("submit"));
            actions = actions
                .child(tracked(
                    &skip_id,
                    btn_secondary(skip_id.clone(), ch.gate_question_skip()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.submit_restored_question(r_skip.clone(), g_skip.clone(), true, cx);
                        },
                    )),
                ))
                .child(tracked(
                    &sub_id,
                    btn_primary(sub_id.clone(), ch.gates_submit_answer()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.submit_restored_question(r_sub.clone(), g_sub.clone(), false, cx);
                        },
                    )),
                ));
        }
        PendingGateKind::Plan => {
            if let Some(HumanGateBody::Plan {
                markdown,
                title,
                board,
                ..
            }) = card.map(|c| c.body)
            {
                if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
                    body = body.child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(title)),
                    );
                }
                if !markdown.trim().is_empty() {
                    body = body.child(
                        div()
                            .id(id("plan-md"))
                            .max_h(px(160.0))
                            .p(px(8.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.sunken))
                            .overflow_y_scrollbar()
                            .child(markdown_view(id("plan-body"), markdown)),
                    );
                }
                if let Some(draft) = board {
                    body = body.child(board_draft_preview(&draft, cx));
                }
            }
            if let Some(revise_input) = view.restored_gate_inputs.get(&key) {
                body = body.child(text_input(&revise_input.input));
            }
            let approved_text = ch.plan_approved_text().to_owned();
            let (r_rev, g_rev) = (gate.run_id.clone(), gate.gate_id.clone());
            let rev_id = id("plan-revise");
            actions = actions
                .child(answer_button(
                    gate,
                    "plan-reject",
                    ch.resume_plan_reject(),
                    BtnStyle::Ghost,
                    RestoredAnswer::PlanReject,
                    cx,
                ))
                .child(tracked(
                    &rev_id,
                    btn_secondary(rev_id.clone(), ch.resume_plan_revise()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.submit_restored_plan_revise(r_rev.clone(), g_rev.clone(), cx);
                        },
                    )),
                ))
                .child(answer_button(
                    gate,
                    "plan-approve-ask",
                    ch.gates_approve_ask(),
                    BtnStyle::Secondary,
                    RestoredAnswer::PlanApprove {
                        mode: Some(ToolApproval::Ask),
                        text: Some(approved_text.clone()),
                    },
                    cx,
                ))
                .child(answer_button(
                    gate,
                    "plan-approve",
                    ch.resume_plan_approve(),
                    BtnStyle::Primary,
                    RestoredAnswer::PlanApprove {
                        mode: None,
                        text: Some(approved_text),
                    },
                    cx,
                ));
        }
        PendingGateKind::BoardNode => {
            body = body.child(
                div()
                    .text_color(to_hsla(p.ink))
                    .child(ch.board_node_waiting_confirm()),
            );
            let (g_rej, g_yes) = (gate.gate_id.clone(), gate.gate_id.clone());
            let (rej_id, yes_id) = (id("reject"), id("confirm"));
            actions = actions
                .child(tracked(
                    &rej_id,
                    btn_secondary(rej_id.clone(), ch.board_node_reject()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.confirm_kept_board_node(g_rej.clone(), false, cx)
                        },
                    )),
                ))
                .child(tracked(
                    &yes_id,
                    btn_primary(yes_id.clone(), ch.board_node_confirm()).on_click(cx.listener(
                        move |this, _, _, cx| this.confirm_kept_board_node(g_yes.clone(), true, cx),
                    )),
                ));
        }
    }

    let row_bounds = format!("kept-{}-{}", gate.run_id, gate.gate_id);
    let row = v_col()
        .id(id("row"))
        .w_full()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(8.0))
        .text_xs()
        .child(
            div()
                .text_color(to_hsla(p.muted))
                .child(ch.resume_gate_restored()),
        )
        .child(body)
        .child(actions);
    track_test_bounds(row, move || row_bounds.clone()).into_any_element()
}
