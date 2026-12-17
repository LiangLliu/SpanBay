//! Floating top-accented AskUser Question and Plan Approval cards docked above the Chat
//! composer.

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div, px,
};
use spanbay_desktop::core::app::agent_plan_approve;
use spanbay_desktop::core::model::agent::{HumanGateBody, HumanGateDto};
use spanbay_desktop::core::model::settings::ToolApproval;
use spanbay_desktop::shortcuts::contexts;
use spanbay_desktop::state::GraphNodeStatus;

use crate::app::actions::{SkipGate, SubmitGate, ToggleGateOption, format_live_key};
use crate::ui::{
    InputEvent, InputState, ScrollableElement as _, Tone, WaitKind, badge, btn_ghost, btn_primary,
    btn_secondary, choice_chip, h_row, markdown_view, palette, status_badge, text_input, to_hsla,
    v_col,
};

use super::ChatView;
use super::composer_triggers_tokens::ComposerSubmitBackup;
use super::gates_extra::board_draft_preview;

/// The "Other" field of a secondary question card and the subscription that answers from it;
/// both go away with the card.
pub struct QuestionInput {
    pub input: Entity<InputState>,
    _subscription: Subscription,
}

impl ChatView {
    pub fn approve_plan(
        &mut self,
        mode: Option<ToolApproval>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            return;
        }
        // The approval goes to the model in the interface language, followed by any composer note.
        let (note, skills, contexts, draft_backup) = self.extract_composer_payload(cx);
        let backup = ComposerSubmitBackup {
            draft: draft_backup,
            attachments: Vec::new(),
            diff_comments: Vec::new(),
            handoff: None,
        };
        let mut text = crate::ui::tr(cx).chat().plan_approved_text().to_owned();
        if !note.is_empty() {
            text.push_str("\n\n");
            text.push_str(&note);
        }
        self.close_trigger_popup(false, cx);
        self.plan_revising = false;
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        self.reset_composer_placeholder(window, cx);
        let sid_check = sid.clone();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                agent_plan_approve(&state, &sid, Some(text), mode, skills, contexts).await
            },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    if res.is_err() {
                        this.save_backup_draft_for_session(&sid_check, &backup.draft, cx);
                    }
                    return;
                }
                match res {
                    Ok(_) => {
                        this.plan_mode = false;
                        this.plan_revising = false;
                        if let Some(m) = mode
                            && let Some(session) = &mut this.session
                        {
                            session.permission_mode = m;
                        }
                        // Only the plan is settled; other runs' questions keep waiting.
                        this.thread
                            .open_gates
                            .retain(|(_, g)| !matches!(g.body, HumanGateBody::Plan { .. }));
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).chat().act_plan_approved().into(),
                        ));
                    }
                    Err(e) => {
                        this.restore_composer_backup(backup);
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// "Keep planning": the next composer text revises the plan (sent by ↵ while the gate waits).
    pub fn keep_planning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.plan_revising = true;
        let hint = crate::ui::tr(cx).chat().gates_keep_planning_hint();
        self.composer.update(cx, |c, cx| {
            c.set_placeholder(hint, window, cx);
            c.focus(window, cx);
        });
        cx.notify();
    }

    /// Selects or toggles option `idx` (1-based) on the question gate of `call_id`.
    pub fn toggle_question_choice(
        &mut self,
        call_id: &str,
        idx: u8,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .question_draft_choices
            .entry(call_id.to_owned())
            .or_default();
        if multi {
            if let Some(pos) = entry.iter().position(|&v| v == idx) {
                entry.remove(pos);
            } else {
                entry.push(idx);
            }
        } else if entry.contains(&idx) {
            entry.clear();
        } else {
            entry.clear();
            entry.push(idx);
        }
        cx.notify();
    }

    /// Ensures every open question card has its own [`InputState`] entity and
    /// `PressEnter` / `Change` subscription so multiple open question cards never share one input.
    pub(super) fn sync_question_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.question_other_inputs.is_empty() {
            let gates = &self.thread.open_gates;
            self.question_other_inputs.retain(|cid, _| {
                gates.iter().any(|(_, g)| {
                    g.call_id == *cid && matches!(g.body, HumanGateBody::Question { .. })
                })
            });
        }
        // Allocates only when a card is new.
        let missing: Vec<(String, String, bool)> = self
            .thread
            .open_gates
            .iter()
            .filter_map(|(run_id, g)| match g.body {
                HumanGateBody::Question { multi, .. }
                    if !self.question_other_inputs.contains_key(&g.call_id) =>
                {
                    Some((run_id.clone(), g.call_id.clone(), multi))
                }
                _ => None,
            })
            .collect();
        for (run_id, cid, multi) in missing {
            let ph = crate::ui::tr(cx).chat().ph_custom_answer();
            let input: Entity<InputState> =
                cx.new(|cx| InputState::new(window, cx).placeholder(ph));
            let cid_sub = cid.clone();
            let rid_sub = run_id;
            let sub =
                cx.subscribe_in(
                    &input,
                    window,
                    move |this, inp, ev: &InputEvent, _, cx| match ev {
                        InputEvent::PressEnter { .. } => {
                            this.answer_question(rid_sub.clone(), cid_sub.clone(), false, cx);
                        }
                        InputEvent::Change if !multi => {
                            if !inp.read(cx).value().trim().is_empty()
                                && let Some(choices) = this.question_draft_choices.get_mut(&cid_sub)
                                && !choices.is_empty()
                            {
                                choices.clear();
                                cx.notify();
                            }
                        }
                        _ => {}
                    },
                );
            self.question_other_inputs.insert(
                cid,
                QuestionInput {
                    input,
                    _subscription: sub,
                },
            );
        }
    }
}

pub fn render_human_gate(
    view: &ChatView,
    run_id: &str,
    gate: &HumanGateDto,
    first: bool,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    match &gate.body {
        HumanGateBody::Question {
            question,
            options,
            multi,
            ..
        } => {
            let selected = view
                .question_draft_choices
                .get(&gate.call_id)
                .cloned()
                .unwrap_or_default();
            let mut opts_row = v_col().gap(px(6.0));
            for (i, opt) in options.iter().enumerate() {
                let idx = (i + 1) as u8;
                let active = selected.contains(&idx);
                let cid = gate.call_id.clone();
                let is_multi = *multi;
                opts_row = opts_row.child(
                    h_row()
                        .gap(px(8.0))
                        .child(
                            choice_chip(
                                SharedString::from(format!("q-opt-{}-{idx}", gate.call_id)),
                                format!("{idx}. {}", opt.label),
                                active,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.toggle_question_choice(&cid, idx, is_multi, cx);
                                },
                            )),
                        )
                        .children(opt.detail.as_ref().map(|d| {
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .truncate()
                                .child(d.clone())
                        })),
                );
            }
            let r_sub = run_id.to_owned();
            let c_sub = gate.call_id.clone();
            let r_skip = run_id.to_owned();
            let c_skip = gate.call_id.clone();
            let mut card = v_col().w_full();
            if first {
                let c_opt = gate.call_id.clone();
                let (r_sub_act, c_sub_act) = (run_id.to_owned(), gate.call_id.clone());
                let (r_skip_act, c_skip_act) = (run_id.to_owned(), gate.call_id.clone());
                let opt_len = options.len();
                let is_multi = *multi;
                card = card
                    .key_context(contexts::CHAT_GATE_CARD)
                    .track_focus(&view.gate_focus)
                    .on_action(cx.listener(move |this, action: &ToggleGateOption, _, cx| {
                        if this.active_modal.is_some() {
                            cx.propagate();
                            return;
                        }
                        let idx = action.0;
                        if usize::from(idx) >= 1 && usize::from(idx) <= opt_len {
                            this.toggle_question_choice(&c_opt, idx, is_multi, cx);
                        } else {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &SubmitGate, _, cx| {
                        if this.active_modal.is_some() {
                            cx.propagate();
                            return;
                        }
                        this.answer_question(r_sub_act.clone(), c_sub_act.clone(), false, cx);
                    }))
                    .on_action(cx.listener(move |this, _: &SkipGate, window, cx| {
                        if this.active_modal.is_some() {
                            this.dismiss_modal_if_open(cx);
                            return;
                        }
                        let in_other = this
                            .question_other_inputs
                            .get(&c_skip_act)
                            .is_some_and(|q| q.input.read(cx).focus_handle(cx).is_focused(window))
                            || this
                                .question_other_input
                                .read(cx)
                                .focus_handle(cx)
                                .is_focused(window);
                        if in_other {
                            window.focus(&this.gate_focus, cx);
                            cx.notify();
                        } else {
                            this.answer_question(r_skip_act.clone(), c_skip_act.clone(), true, cx);
                        }
                    }));
            }
            card.child(
                v_col()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .child(status_badge(
                                GraphNodeStatus::Waiting,
                                Some(WaitKind::Question),
                                cx,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.ink))
                                    .child(ch.gates_agent_question()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(question.clone())),
                    )
                    .child(opts_row)
                    .child(text_input(
                        view.question_other_inputs
                            .get(&gate.call_id)
                            .map_or(&view.question_other_input, |q| &q.input),
                    ))
                    .child(
                        h_row()
                            .w_full()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.faint))
                                    .child(ch.gates_question_keys(
                                        format_live_key("enter", cx),
                                        format_live_key("escape", cx),
                                    )),
                            )
                            .child(
                                h_row()
                                    .gap(px(6.0))
                                    .child(
                                        btn_secondary(
                                            SharedString::from(format!("q-skip-{}", gate.call_id)),
                                            ch.gate_question_skip(),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.answer_question(
                                                    r_skip.clone(),
                                                    c_skip.clone(),
                                                    true,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    )
                                    .child(
                                        btn_primary(
                                            SharedString::from(format!(
                                                "q-submit-{}",
                                                gate.call_id
                                            )),
                                            ch.gates_submit_answer(),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.answer_question(
                                                    r_sub.clone(),
                                                    c_sub.clone(),
                                                    false,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
        }
        HumanGateBody::Plan {
            markdown,
            title,
            steps,
            board,
            ..
        } => {
            let count_badge = ch.gates_steps(steps);
            let body_el = {
                div()
                    .id(SharedString::from(format!("plan-md-{}", gate.id)))
                    .max_h(px(220.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.sunken))
                    .overflow_y_scrollbar()
                    .child(markdown_view(
                        SharedString::from(format!("plan-body-{}", gate.id)),
                        markdown.clone(),
                    ))
                    .into_any_element()
            };

            let mut card = v_col().w_full();
            if first {
                card = card
                    .key_context(contexts::CHAT_GATE_CARD)
                    .track_focus(&view.gate_focus)
                    .on_action(cx.listener(|this, _: &SubmitGate, window, cx| {
                        if this.active_modal.is_some() {
                            cx.propagate();
                            return;
                        }
                        this.approve_plan(Some(ToolApproval::AutoReadOnly), window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &SkipGate, window, cx| {
                        if this.active_modal.is_some() {
                            this.dismiss_modal_if_open(cx);
                            return;
                        }
                        this.keep_planning(window, cx);
                    }));
            }
            card.child(
                v_col()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .child(
                        h_row()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_row()
                                    .gap(px(6.0))
                                    .child(status_badge(
                                        GraphNodeStatus::Waiting,
                                        Some(WaitKind::Plan),
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.ink))
                                            .child(ch.gates_plan_submitted()),
                                    ),
                            )
                            .child(h_row().gap(px(5.0)).child(badge(
                                count_badge,
                                Tone::Neutral,
                                cx,
                            ))),
                    )
                    .children(title.as_ref().map(|t| {
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(t.clone()))
                    }))
                    .child(body_el)
                    .children(board.as_ref().map(|draft| board_draft_preview(draft, cx)))
                    .children(view.plan_revising.then(|| {
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.accent_ink))
                            .child(ch.gates_revise_waiting(format_live_key("enter", cx)))
                    }))
                    .child(
                        h_row()
                            .w_full()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.faint))
                                    .child(ch.gates_plan_keys(
                                        format_live_key("enter", cx),
                                        format_live_key("escape", cx),
                                    )),
                            )
                            .child(
                                h_row()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        btn_ghost(
                                            SharedString::from(format!("plan-keep-{}", gate.id)),
                                            ch.gates_keep_planning(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.keep_planning(window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        btn_secondary(
                                            SharedString::from(format!("plan-ask-{}", gate.id)),
                                            ch.gates_approve_ask(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.approve_plan(
                                                    Some(ToolApproval::Ask),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    )
                                    .child(
                                        btn_primary(
                                            SharedString::from(format!("plan-go-{}", gate.id)),
                                            ch.gates_approve_execute(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.approve_plan(
                                                    Some(ToolApproval::AutoReadOnly),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
        }
    }
}
