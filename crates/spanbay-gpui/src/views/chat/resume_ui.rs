//! What an interrupted run left for the user after the app restarted: the dock
//! row that continues or drops the run, and per-card state/actions for restored gates.

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use spanbay_desktop::core::app::{
    RestoredAnswer, agent_board_node_confirm, agent_gate_answer, agent_run_dismiss,
    agent_run_resume,
};
use spanbay_desktop::core::model::agent::resume::{
    PendingGateKind, ResumeState, UnresumableReason,
};
use spanbay_desktop::core::model::agent::{
    AgentQuestionAnswer, AgentRunKind, AgentRunStatus, HumanGateBody, HumanGateDto,
};

use crate::ui::{
    InputEvent, InputState, Tone, btn_ghost, btn_primary, h_row, palette, to_hsla,
    track_test_bounds,
};

use super::ChatView;
use super::resume_gates::render_kept_gate;

/// Per-card text input ("Other" answer on a restored question, or revision text on a restored
/// plan) and its event subscription; dropped as soon as the gate disappears.
pub struct RestoredGateInput {
    pub input: Entity<InputState>,
    _subscription: Subscription,
}

pub(super) fn tracked(id: &SharedString, el: impl IntoElement) -> AnyElement {
    let key = id.to_string();
    track_test_bounds(div().child(el), move || key.clone()).into_any_element()
}

impl ChatView {
    /// Drops draft choices and text inputs whose `(run_id, gate_id)` is no longer in
    /// `restored_gates`.
    pub(super) fn prune_restored_gate_drafts(&mut self) {
        let keep = |(run_id, gate_id): &(String, String)| {
            self.restored_gates
                .iter()
                .any(|g| g.run_id == *run_id && g.gate_id == *gate_id)
        };
        self.restored_question_choices.retain(|k, _| keep(k));
        self.restored_gate_inputs.retain(|k, _| keep(k));
    }

    /// Ensures every restored Question ("Other") and Plan (revision feedback) card visible in the
    /// open chat (including hidden child sessions) has its own [`InputState`] keyed by
    /// `(run_id, gate_id)`.
    pub(super) fn sync_restored_gate_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.thread.session_id.is_empty() {
            self.restored_gate_inputs.clear();
            return;
        }
        if !self.restored_gate_inputs.is_empty() {
            self.restored_gate_inputs.retain(|(run_id, gate_id), _| {
                self.restored_gates.iter().any(|g| {
                    g.run_id == *run_id
                        && g.gate_id == *gate_id
                        && matches!(g.kind, PendingGateKind::Question | PendingGateKind::Plan)
                })
            });
        }
        let missing: Vec<(String, String, PendingGateKind, bool)> = self
            .restored_gates
            .iter()
            .filter(|g| {
                matches!(g.kind, PendingGateKind::Question | PendingGateKind::Plan)
                    && !self
                        .restored_gate_inputs
                        .contains_key(&(g.run_id.clone(), g.gate_id.clone()))
            })
            .map(|g| {
                let multi = serde_json::from_value::<HumanGateDto>(g.payload.clone())
                    .ok()
                    .is_some_and(|card| {
                        matches!(card.body, HumanGateBody::Question { multi: true, .. })
                    });
                (g.run_id.clone(), g.gate_id.clone(), g.kind, multi)
            })
            .collect();
        for (run_id, gate_id, kind, multi) in missing {
            let ph = match kind {
                PendingGateKind::Plan => crate::ui::tr(cx).chat().resume_plan_revise_ph(),
                _ => crate::ui::tr(cx).chat().ph_custom_answer(),
            };
            let input: Entity<InputState> =
                cx.new(|cx| InputState::new(window, cx).placeholder(ph));
            let key = (run_id.clone(), gate_id.clone());
            let (rid_sub, gid_sub, key_sub) = (run_id, gate_id, key.clone());
            let sub =
                cx.subscribe_in(
                    &input,
                    window,
                    move |this, inp, ev: &InputEvent, _, cx| match ev {
                        InputEvent::PressEnter { .. } if kind == PendingGateKind::Question => {
                            this.submit_restored_question(
                                rid_sub.clone(),
                                gid_sub.clone(),
                                false,
                                cx,
                            );
                        }
                        InputEvent::PressEnter { .. } if kind == PendingGateKind::Plan => {
                            this.submit_restored_plan_revise(rid_sub.clone(), gid_sub.clone(), cx);
                        }
                        InputEvent::Change if kind == PendingGateKind::Question && !multi => {
                            if !inp.read(cx).value().trim().is_empty()
                                && let Some(choices) =
                                    this.restored_question_choices.get_mut(&key_sub)
                                && !choices.is_empty()
                            {
                                choices.clear();
                                cx.notify();
                            }
                        }
                        _ => {}
                    },
                );
            self.restored_gate_inputs.insert(
                key,
                RestoredGateInput {
                    input,
                    _subscription: sub,
                },
            );
        }
    }

    /// Selects or toggles 1-based option `idx` on a restored question card keyed by `key`.
    pub(super) fn toggle_restored_question_choice(
        &mut self,
        key: (String, String),
        idx: u8,
        multi: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .restored_question_choices
            .entry(key.clone())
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
            if let Some(other) = self.restored_gate_inputs.get(&key)
                && !other.input.read(cx).value().is_empty()
            {
                other
                    .input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
            }
        }
        cx.notify();
    }

    /// Submits (or skips) the restored question gate `(run_id, gate_id)`.
    pub(super) fn submit_restored_question(
        &mut self,
        run_id: String,
        gate_id: String,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        let key = (run_id.clone(), gate_id.clone());
        let answer = if skipped {
            AgentQuestionAnswer {
                skipped: true,
                ..AgentQuestionAnswer::default()
            }
        } else {
            let mut choices = self
                .restored_question_choices
                .get(&key)
                .cloned()
                .unwrap_or_default();
            choices.sort_unstable();
            let other = self
                .restored_gate_inputs
                .get(&key)
                .map(|entry| entry.input.read(cx).value().trim().to_owned())
                .filter(|text| !text.is_empty());
            AgentQuestionAnswer {
                choices,
                other,
                skipped: false,
            }
        };
        self.answer_kept_gate(run_id, gate_id, RestoredAnswer::Question(answer), cx);
    }

    /// Sends inline revision feedback for the restored plan gate `(run_id, gate_id)`.
    pub(super) fn submit_restored_plan_revise(
        &mut self,
        run_id: String,
        gate_id: String,
        cx: &mut Context<Self>,
    ) {
        let key = (run_id.clone(), gate_id.clone());
        let text = self
            .restored_gate_inputs
            .get(&key)
            .map(|entry| entry.input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            let hint = crate::ui::tr(cx).chat().resume_plan_revise_empty();
            self.status_msg = Some((Tone::Warning, hint.into()));
            cx.notify();
            return;
        }
        self.answer_kept_gate(run_id, gate_id, RestoredAnswer::PlanRevise { text }, cx);
    }

    /// Continue (`resume`) or drop the interrupted run `run_id`.
    fn settle_interrupted(&mut self, run_id: String, resume: bool, cx: &mut Context<Self>) {
        let sid_check = self.thread.session_id.clone();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                if resume {
                    agent_run_resume(&state, &run_id).await.map(|_| true)
                } else {
                    agent_run_dismiss(&state, &run_id).await
                }
            },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(true) => {}
                    Ok(false) => {
                        let stale = crate::ui::tr(cx).chat().resume_stale();
                        this.status_msg = Some((Tone::Warning, stale.into()));
                    }
                    Err(error) => {
                        this.status_msg = Some((Tone::Danger, error.message().to_owned()));
                    }
                }
                this.reload_session_after_resume(cx);
            },
        );
    }

    /// Answers gate `gate_id` that run `run_id` kept from before the restart.
    pub(super) fn answer_kept_gate(
        &mut self,
        run_id: String,
        gate_id: String,
        answer: RestoredAnswer,
        cx: &mut Context<Self>,
    ) {
        let sid_check = self.thread.session_id.clone();
        let is_plan_approve = matches!(answer, RestoredAnswer::PlanApprove { .. });
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_gate_answer(&state, &run_id, &gate_id, answer).await },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(true) if is_plan_approve => {
                        this.plan_mode = false;
                        this.plan_revising = false;
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).chat().act_plan_approved().into(),
                        ));
                    }
                    Ok(true) => {}
                    Ok(false) => {
                        let stale = crate::ui::tr(cx).chat().resume_stale();
                        this.status_msg = Some((Tone::Warning, stale.into()));
                    }
                    Err(error) => {
                        this.status_msg = Some((Tone::Danger, error.message().to_owned()));
                    }
                }
                this.reload_session_after_resume(cx);
            },
        );
    }

    /// Confirms (`confirm`) or rejects the restored board checkpoint `gate_id`.
    pub(super) fn confirm_kept_board_node(
        &mut self,
        gate_id: String,
        confirm: bool,
        cx: &mut Context<Self>,
    ) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            return;
        }
        let sid_check = sid.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_board_node_confirm(state, &sid, &gate_id, confirm),
            move |this, answered, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                let ch = crate::ui::tr(cx).chat();
                this.status_msg = Some(if answered {
                    let msg = if confirm {
                        ch.board_node_confirmed()
                    } else {
                        ch.board_node_rejected()
                    };
                    (Tone::Success, msg.into())
                } else {
                    (Tone::Warning, ch.resume_stale().into())
                });
                this.reload_session_after_resume(cx);
            },
        );
    }

    /// Reloads session detail, queue, restored gates and board state after any resume action.
    fn reload_session_after_resume(&mut self, cx: &mut Context<Self>) {
        let sid = self.thread.session_id.clone();
        if !sid.is_empty() {
            self.ensure_subscribed(&sid, cx);
            self.refresh_after_turn(cx);
            self.load_board(cx);
        }
        cx.notify();
    }
}

/// The dock rows of the open chat: its interrupted run, then the gates it (and its hidden child
/// chats) kept, oldest first.
pub(super) fn dock_rows(view: &ChatView, cx: &mut Context<ChatView>) -> Vec<AnyElement> {
    if view.thread.session_id.is_empty() {
        return Vec::new();
    }
    let mut rows: Vec<AnyElement> = view
        .restored_gates
        .iter()
        .map(|gate| render_kept_gate(view, gate, cx))
        .collect();
    if let Some(row) = render_interrupted(view, cx) {
        rows.insert(0, row);
    }
    rows
}

/// "Continue" and "Don't continue" for a resumable top-level (`Main`) run; why not for one that
/// cannot be resumed. Sub-agent and board-node chats resume through their parent or board.
fn render_interrupted(view: &ChatView, cx: &mut Context<ChatView>) -> Option<AnyElement> {
    let run = view.thread.active_run.as_ref()?;
    if run.kind != AgentRunKind::Main || run.status != AgentRunStatus::Interrupted {
        return None;
    }
    let resume = run.resume.as_ref()?;
    let ch = crate::ui::tr(cx).chat();
    let p = palette(cx);
    let row = h_row()
        .w_full()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(8.0))
        .text_xs();
    match resume.state {
        ResumeState::Resumable => {
            let (go, drop) = (run.run_id.clone(), run.run_id.clone());
            let go_id = SharedString::from("chat-resume-continue");
            let drop_id = SharedString::from("chat-resume-dismiss");
            Some(
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(to_hsla(p.ink))
                        .child(ch.resume_resumable()),
                )
                .child(tracked(
                    &go_id,
                    btn_primary(go_id.clone(), ch.resume_continue()).on_click(cx.listener(
                        move |this, _, _, cx| this.settle_interrupted(go.clone(), true, cx),
                    )),
                ))
                .child(tracked(
                    &drop_id,
                    btn_ghost(drop_id.clone(), ch.resume_dismiss()).on_click(cx.listener(
                        move |this, _, _, cx| this.settle_interrupted(drop.clone(), false, cx),
                    )),
                ))
                .into_any_element(),
            )
        }
        ResumeState::Unresumable => {
            let note = resume.note.as_deref();
            let is = |reason: UnresumableReason| note == Some(reason.as_str());
            let reason = if is(UnresumableReason::Format) {
                ch.resume_reason_format().to_owned()
            } else if is(UnresumableReason::Deleted) {
                ch.resume_reason_deleted().to_owned()
            } else if is(UnresumableReason::Model) {
                ch.resume_reason_model().to_owned()
            } else if is(UnresumableReason::Workspace) {
                ch.resume_reason_workspace().to_owned()
            } else if is(UnresumableReason::Limit) {
                ch.resume_reason_limit(spanbay_desktop::core::agent::limits::MAX_RESUMES)
            } else if is(UnresumableReason::Steps) {
                ch.resume_reason_steps().to_owned()
            } else {
                ch.resume_reason_kind().to_owned()
            };
            Some(
                row.text_color(to_hsla(p.muted))
                    .child(SharedString::from(ch.resume_unresumable(reason)))
                    .into_any_element(),
            )
        }
        ResumeState::None | ResumeState::Resumed | ResumeState::Dismissed => None,
    }
}
