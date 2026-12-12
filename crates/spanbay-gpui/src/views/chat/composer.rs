//! Bottom floating dock for AI Chat: open gates (AskUser / Plan), pending approval cards,
//! cost pause, editable queued turns bar, single working/todo strip, attachment/skill/comment
//! chips, and slimmed 5-control composer.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, Window, div, px,
};
use spanbay_desktop::core::agent::attachments::attachment_parts;
use spanbay_desktop::core::app::agent_queue_update_impl;

use crate::ui::{
    Disableable as _, ScrollableElement as _, Tone, UiIcon, alert_banner, badge, btn_danger,
    btn_ghost, btn_icon, btn_primary, h_row, icon_xs, palette, round_icon_btn, to_hsla, v_col,
};

use super::ChatView;
use super::approval_card::{approval_tone, render_approval_gate, render_approval_result};
use super::composer_popovers::{
    render_board_mode_popover, render_model_popover, render_perm_popover,
};
use super::composer_triggers_tokens::{ComposerSubmitBackup, hub_part_attachment_id};
use super::composer_triggers_ui::{
    render_composer_textarea_with_triggers, render_slash_trigger_button,
    wrap_composer_card_for_triggers,
};
use super::context_meter::render_context_meter;
use super::gates_board::render_gate;
use super::gates_extra::render_cost_pause;
use super::todos::render_todo_panel;

impl ChatView {
    pub fn apply_starter(
        &mut self,
        text: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |c, cx| c.set_value(text, window, cx));
        cx.notify();
    }

    pub fn accept_handoff_draft(
        &mut self,
        title: String,
        context_markdown: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_sid = self.thread.session_id.clone();
        if !prev_sid.is_empty() && (!self.thread.messages.is_empty() || self.is_run_active()) {
            self.save_composer_draft_for(&prev_sid, cx);
            self.reset_session_view(String::new(), None, cx);
        }
        self.pending_draft_sync = None;
        self.editing_queue_id = None;
        self.triggers.editing_queue_prior_draft = None;
        self.triggers.pending_chip_meta_upgrade = false;
        self.triggers.pending_synthetic_chip_fold = false;
        self.composer
            .update(cx, |c, cx| c.set_value(context_markdown, window, cx));
        self.status_msg = Some((
            Tone::Accent,
            crate::ui::tr(cx).chat().act_context_attached(&title),
        ));
        cx.notify();
    }

    pub fn save_edited_queued_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(qid) = self.editing_queue_id.clone() else {
            return;
        };
        let sid = self.thread.session_id.clone();
        let (raw_text, skills, mut contexts, draft_backup) = self.extract_composer_payload(cx);
        for ctx in &self.triggers.editing_queue_preserved_contexts {
            if !contexts.contains(ctx) {
                contexts.push(ctx.clone());
            }
        }
        if sid.is_empty()
            || (raw_text.is_empty()
                && self.diff_comments.is_empty()
                && self.pending_attachments.is_empty()
                && self.triggers.editing_queue_preserved_parts.is_empty()
                && contexts.is_empty()
                && skills.is_empty())
        {
            // Keep edit mode active so empty submit with remaining edits doesn't discard state.
            cx.notify();
            return;
        }
        self.editing_queue_id = None;
        self.triggers.queue_edit_lookup_epoch =
            self.triggers.queue_edit_lookup_epoch.wrapping_add(1);
        self.triggers.pending_chip_meta_upgrade = false;
        self.triggers.pending_synthetic_chip_fold = false;
        self.close_trigger_popup(false, cx);
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        let (text, diff_comments_backup) = self.prepend_diff_comments_with_backup(raw_text);
        let atts = std::mem::take(&mut self.pending_attachments);
        let preserved_parts = std::mem::take(&mut self.triggers.editing_queue_preserved_parts);
        let preserved_contexts =
            std::mem::take(&mut self.triggers.editing_queue_preserved_contexts);
        let prior_draft = self.triggers.editing_queue_prior_draft.take();
        let mut parts = attachment_parts(&atts, &text);
        for part in &preserved_parts {
            let dup =
                hub_part_attachment_id(part).is_some_and(|id| atts.iter().any(|a| a.id == id));
            if !dup {
                parts.push(part.clone());
            }
        }
        let backup = ComposerSubmitBackup {
            draft: draft_backup,
            attachments: atts,
            diff_comments: diff_comments_backup,
        };
        let sid_check = sid.clone();
        let qid_for_cb = qid.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_queue_update_impl(state, &sid, &qid, parts, skills, &contexts),
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    match res {
                        Ok(_) => {
                            if let Some(prior) = prior_draft
                                && (!prior.draft.text.is_empty() || !prior.draft.tokens.is_empty())
                            {
                                this.save_backup_draft_for_session(&sid_check, &prior.draft, cx);
                            }
                        }
                        Err(_) => {
                            this.save_backup_draft_for_session(&sid_check, &backup.draft, cx);
                        }
                    }
                    return;
                }
                match res {
                    Ok(q) => {
                        this.thread.queued_turns = q;
                        this.reconcile_editing_queue_id(cx);
                        if let Some(prior) = prior_draft
                            && (!prior.draft.text.is_empty()
                                || !prior.draft.tokens.is_empty()
                                || !prior.attachments.is_empty())
                            && this.composer.read(cx).value().is_empty()
                            && this.pending_draft_sync.is_none()
                        {
                            this.restore_composer_backup(prior);
                        }
                    }
                    Err(e) => {
                        this.restore_composer_backup(backup);
                        if this.thread.queued_turns.iter().any(|q| q.id == qid_for_cb) {
                            this.editing_queue_id = Some(qid_for_cb);
                            this.triggers.editing_queue_preserved_parts = preserved_parts;
                            this.triggers.editing_queue_preserved_contexts = preserved_contexts;
                            this.triggers.editing_queue_prior_draft = prior_draft;
                        }
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }
}

pub fn render_dock(
    view: &ChatView,
    stack_max_h: Pixels,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let running = view.is_run_active();

    let mut stack: Vec<(Option<Tone>, AnyElement)> = Vec::new();
    for (ix, (run_id, gate)) in view.thread.open_gates.iter().enumerate() {
        let row = render_gate(view, run_id, gate, ix == 0, cx);
        stack.push((Some(Tone::Accent), row));
    }
    for (ix, appr) in view.thread.pending_approvals.iter().enumerate() {
        let row = render_approval_gate(view, appr, ix == 0, cx).into_any_element();
        stack.push((Some(approval_tone(appr)), row));
    }
    if view.thread.pending_approvals.is_empty()
        && let Some(notice) = &view.last_approval_notice
    {
        stack.push((None, render_approval_result(notice, cx).into_any_element()));
    }
    if let Some(pause) = &view.thread.cost_pause {
        stack.push((
            Some(Tone::Warning),
            render_cost_pause(view, pause, cx).into_any_element(),
        ));
    }
    if !view.thread.queued_turns.is_empty() {
        stack.push((None, render_editable_queue_bar(view, cx).into_any_element()));
    }
    if let Some(todos) = render_todo_panel(view, cx) {
        stack.push((None, todos.into_any_element()));
    }

    // One tray above the input: rows share the card border, split by 1px dividers, scroll past the cap.
    // Gate-like rows get a 3px tone bar + soft tint (the tray tint paints the rounded corners).
    let tray_line = to_hsla(p.line.composite_over(p.pane));
    let tray = (!stack.is_empty()).then(|| {
        let mut rows = v_col().w_full();
        for (ix, (tone, row)) in stack.into_iter().enumerate() {
            let mut cell = div().w_full().child(row);
            if let Some(tone) = tone {
                let (bar, soft) = match tone {
                    Tone::Danger => (p.bad, p.bad_soft),
                    Tone::Warning => (p.warn, p.warn_soft),
                    _ => (p.accent, p.accent_soft),
                };
                cell = cell
                    .border_l(px(3.0))
                    .border_color(to_hsla(bar))
                    .bg(to_hsla(soft));
                if ix == 0 {
                    cell = cell.rounded_t(px(13.0));
                }
            }
            let mut outer = div().w_full().child(cell);
            if ix > 0 {
                outer = outer.border_t_1().border_color(tray_line);
            }
            rows = rows.child(outer);
        }
        div()
            .id("chat-dock-stack")
            .w_full()
            .max_h(stack_max_h)
            .rounded_t(px(13.0))
            .bg(to_hsla(p.pane))
            .border_b_1()
            .border_color(tray_line)
            .overflow_y_scrollbar()
            .child(rows)
    });

    let perm_mode = view
        .session
        .as_ref()
        .map(|s| s.permission_mode)
        .unwrap_or_default();
    let no_model_configured = !view.has_usable_model();
    let active_model_label = match view.session.as_ref().and_then(|s| s.target.as_ref()) {
        Some(t) => view.format_target_label(t),
        None => view.auto_model_label(cx).map_or_else(
            || ch.composer_no_model().into(),
            |label| ch.composer_auto(label),
        ),
    };

    let mut composer_card = v_col()
        .w_full()
        .px(px(12.0))
        .pt(px(8.0))
        .pb(px(8.0))
        .gap(px(6.0));

    if let Some(editing_id) = &view.editing_queue_id
        && let Some(pos) = view
            .thread
            .queued_turns
            .iter()
            .position(|q| &q.id == editing_id)
    {
        composer_card = composer_card.child(
            h_row()
                .id("chat-queue-edit-banner")
                .w_full()
                .justify_between()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.accent_soft))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.accent_ink))
                        .child(ch.queue_editing_banner(pos + 1)),
                )
                .child(
                    h_row()
                        .gap(px(4.0))
                        .child(
                            btn_ghost("chat-q-edit-cancel", crate::ui::tr(cx).common().cancel())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_edit_queued_turn(window, cx);
                                })),
                        )
                        .child(
                            btn_primary("chat-q-edit-save", ch.queue_save_edit()).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.save_edited_queued_turn(window, cx);
                                }),
                            ),
                        ),
                ),
        );
    }

    if !view.pending_attachments.is_empty() || !view.diff_comments.is_empty() {
        let mut chips = h_row().gap(px(4.0)).flex_wrap();
        for att in &view.pending_attachments {
            let aid = att.id.clone();
            chips = chips.child(
                h_row()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.sunken))
                    .child(icon_xs(UiIcon::FileText))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .child(att.name.clone()),
                    )
                    .child(
                        btn_icon(
                            SharedString::from(format!("chat-att-rm-{}", att.id)),
                            UiIcon::Close,
                        )
                        .tooltip(ch.composer_remove_attachment())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pending_attachments.retain(|a| a.id != aid);
                            cx.notify();
                        })),
                    ),
            );
        }
        for (ix, dc) in view.diff_comments.iter().enumerate() {
            chips = chips.child(
                h_row()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.accent_soft))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.accent_ink))
                            .child(format!("@{}:{} · {}", dc.path, dc.line, dc.comment)),
                    )
                    .child(
                        btn_icon(
                            SharedString::from(format!("chat-dc-rm-{ix}")),
                            UiIcon::Close,
                        )
                        .tooltip(ch.composer_remove_comment())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ix < this.diff_comments.len() {
                                this.diff_comments.remove(ix);
                                cx.notify();
                            }
                        })),
                    ),
            );
        }
        composer_card = composer_card.child(chips);
    }

    if no_model_configured {
        composer_card = composer_card.child(
            div()
                .id("chat-no-model-hint")
                .text_xs()
                .text_color(to_hsla(p.warn))
                .child(ch.composer_no_model_hint()),
        );
    }

    composer_card = composer_card
        .child(render_composer_textarea_with_triggers(view, cx))
        .child(
            h_row()
                .justify_between()
                .gap(px(8.0))
                .pt(px(4.0))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)))
                .child(
                    h_row()
                        .gap(px(4.0))
                        .flex_wrap()
                        .child(
                            btn_icon("chat-attach-btn", UiIcon::Plus)
                                .tooltip(ch.composer_attach_files())
                                .on_click(cx.listener(|this, _, _, cx| this.pick_attachments(cx))),
                        )
                        .child(render_slash_trigger_button(view, cx))
                        .child(render_perm_popover(view, perm_mode, cx))
                        .child(render_board_mode_popover(view, cx)),
                )
                .child(
                    h_row()
                        .gap(px(6.0))
                        .child(render_context_meter(view, cx))
                        .child(render_model_popover(
                            view,
                            active_model_label,
                            no_model_configured,
                            cx,
                        ))
                        .child(if running {
                            h_row()
                                .gap(px(4.0))
                                .child(
                                    btn_ghost(
                                        "chat-queue-send",
                                        crate::ui::tr(cx).common().wire_queue(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.send_message(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    btn_ghost("chat-steer", ch.gates_extra_steer_now())
                                        .tooltip(
                                            ch.composer_steer_run_now_enter(
                                                crate::app::actions::live_shortcut_label(
                                                    "chat.steer_or_send",
                                                    cx,
                                                )
                                                .unwrap_or_else(|| {
                                                    crate::app::actions::format_live_key(
                                                        "secondary-enter",
                                                        cx,
                                                    )
                                                }),
                                            ),
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.steer_active_run(window, cx);
                                        })),
                                )
                                .child(
                                    btn_danger("chat-status-stop", ch.card_stop())
                                        .icon(icon_xs(UiIcon::Stop))
                                        .tooltip(crate::app::actions::label_with_shortcut(
                                            ch.card_stop(),
                                            "run.stop",
                                            cx,
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_active_run(cx);
                                        })),
                                )
                                .into_any_element()
                        } else {
                            round_icon_btn("chat-send", UiIcon::ArrowUp, Tone::Accent)
                                .disabled(no_model_configured)
                                .tooltip(if no_model_configured {
                                    ch.composer_no_model_hint().to_owned()
                                } else {
                                    ch.composer_send_enter(crate::app::actions::format_live_key(
                                        "enter", cx,
                                    ))
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.send_message(window, cx);
                                }))
                                .into_any_element()
                        }),
                ),
        );

    let has_tray = tray.is_some();
    let card = v_col()
        .w_full()
        .rounded(px(14.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
        .shadow_sm()
        .children(tray)
        .child(wrap_composer_card_for_triggers(
            view,
            composer_card,
            has_tray,
            cx,
        ));
    super::chat_column(v_col().pt(px(6.0)).pb(px(10.0)).child(card)).flex_none()
}

fn render_editable_queue_bar(view: &ChatView, cx: &mut Context<ChatView>) -> impl IntoElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let mut box_el = v_col()
        .id("chat-queued-bar")
        .w_full()
        .p(px(8.0))
        .gap(px(5.0))
        .child(if view.thread.queue_paused {
            let actions = h_row()
                .gap(px(4.0))
                .child(
                    btn_primary("chat-q-resume", ch.queue_resume_send())
                        .on_click(cx.listener(|this, _, _, cx| this.queue_resume(cx))),
                )
                .child(
                    btn_ghost("chat-q-clear", ch.queue_clear())
                        .on_click(cx.listener(|this, _, _, cx| this.queue_clear(cx))),
                );
            alert_banner(
                Tone::Warning,
                ch.queue_paused_line(view.thread.queued_turns.len()),
                Some(actions.into_any_element()),
                cx,
            )
        } else {
            h_row()
                .justify_between()
                .child(badge(
                    ch.gates_extra_queued(view.thread.queued_turns.len()),
                    Tone::Accent,
                    cx,
                ))
                .child(
                    btn_ghost("chat-q-clear", ch.queue_clear())
                        .on_click(cx.listener(|this, _, _, cx| this.queue_clear(cx))),
                )
        });

    for (i, q) in view.thread.queued_turns.iter().enumerate() {
        let qid_st = q.id.clone();
        let qid_ed = q.id.clone();
        let qid_rm = q.id.clone();
        let preview: String = q
            .parts
            .iter()
            .filter_map(|part| match part {
                spanbay_desktop::core::model::hub::HubPart::Text { text, .. } => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        box_el = box_el.child(
            h_row()
                .gap(px(6.0))
                .px(px(6.0))
                .py(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(format!("#{} {preview}", i + 1)),
                )
                .children((!view.thread.queue_paused).then(|| {
                    btn_ghost(
                        SharedString::from(format!("chat-q-steer-{}", q.id)),
                        ch.gates_extra_steer_now(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queue_steer(qid_st.clone(), cx);
                    }))
                }))
                .child(
                    btn_ghost(
                        SharedString::from(format!("chat-q-edit-{}", q.id)),
                        ch.queue_edit(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.begin_edit_queued_turn(qid_ed.clone(), window, cx);
                    })),
                )
                .child(
                    btn_icon(
                        SharedString::from(format!("chat-q-rm-{}", q.id)),
                        UiIcon::Close,
                    )
                    .tooltip(ch.queue_remove())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queue_remove(qid_rm.clone(), cx);
                    })),
                ),
        );
    }
    box_el
}
