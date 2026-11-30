//! Keyboard shortcut handlers and root `Chat` action wiring for [`ChatView`].

use std::time::{Duration, Instant};

use gpui_kit::{Context, Div, FollowMode, InteractiveElement as _, KeyContext, Window};
use spanbay_desktop::core::agent::model::{ApprovalDecision, ApprovalScope};
use spanbay_desktop::core::app::{agent_plan_set_impl, agent_run_stop_impl};
use spanbay_desktop::core::logging::{LogLevel, log_line};
use spanbay_desktop::core::model::settings::ToolApproval;
use spanbay_desktop::state::LiveApproval;

use super::ChatView;
use super::composer_triggers_tokens::ComposerSubmitBackup;
use super::types::{ChatModal, ChatSidebarMode};
use crate::app::actions::{
    ApproveOnce, ComposerPopupNext, ComposerPopupPrev, CycleChatMode, CycleTranscriptDensity,
    DenyOrCloseFeedback, FindInView, FocusComposer, NewItem, NextTab, OpenApproveScope, PrevTab,
    RenameItem, SteerOrSend, StopActive, StopAndSend, ToggleDenyFeedback, ToggleReviewPanel,
    contexts,
};
use crate::bridge::{runtime, spawn_async_into};
use crate::ui::{Tone, textarea_is_composing};

impl ChatView {
    /// Attaches the `Chat` key context and all module-scoped named action listeners onto `root`.
    pub(super) fn attach_chat_shortcuts(root: Div, cx: &mut Context<Self>) -> Div {
        root.key_context(contexts::CHAT)
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                this.handle_focus_composer_shortcut(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CycleChatMode, _, cx| {
                this.cycle_chat_mode(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleReviewPanel, _, cx| {
                this.toggle_review(cx);
            }))
            .on_action(cx.listener(|this, _: &CycleTranscriptDensity, _, cx| {
                this.cycle_density(cx);
            }))
            .on_action(cx.listener(|this, _: &StopActive, _, cx| {
                if !this.handle_stop_shortcut(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                this.handle_new_session_shortcut(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindInView, window, cx| {
                this.handle_find_shortcut(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| {
                if !this.handle_cycle_session_shortcut(1, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &PrevTab, _, cx| {
                if !this.handle_cycle_session_shortcut(-1, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &RenameItem, window, cx| {
                if !this.handle_rename_shortcut(window, cx) {
                    cx.propagate();
                }
            }))
    }

    /// Attaches `ChatApprovalCard` context + `ApproveOnce` / `OpenApproveScope` /
    /// `ToggleDenyFeedback` / `DenyOrCloseFeedback` listeners onto the first approval card.
    pub(super) fn attach_approval_card_shortcuts(
        card: Div,
        appr: &LiveApproval,
        focus: &gpui_kit::FocusHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let (run_allow, call_allow) = (appr.run_id.clone(), appr.call_id.clone());
        let appr_scope = appr.clone();
        let call_deny_fb = appr.call_id.clone();
        let (run_esc, call_esc) = (appr.run_id.clone(), appr.call_id.clone());
        card.key_context(contexts::CHAT_APPROVAL_CARD)
            .track_focus(focus)
            .on_action(cx.listener(move |this, _: &ApproveOnce, _, cx| {
                if this.active_modal.is_some() {
                    cx.propagate();
                    return;
                }
                this.answer_approval_ext(
                    run_allow.clone(),
                    call_allow.clone(),
                    ApprovalDecision::Allow,
                    ApprovalScope::Once,
                    false,
                    cx,
                );
            }))
            .on_action(cx.listener(move |this, _: &OpenApproveScope, _, cx| {
                if this.active_modal.is_some() {
                    cx.propagate();
                    return;
                }
                let initial = appr_scope
                    .offered_scopes()
                    .first()
                    .copied()
                    .unwrap_or(ApprovalScope::Once);
                this.active_modal = Some(ChatModal::ScopeApproval {
                    appr: Box::new(appr_scope.clone()),
                    selected: initial,
                });
                cx.notify();
            }))
            .on_action(
                cx.listener(move |this, _: &ToggleDenyFeedback, window, cx| {
                    if this.active_modal.is_some() {
                        cx.propagate();
                        return;
                    }
                    this.start_deny(call_deny_fb.clone(), window, cx);
                }),
            )
            .on_action(
                cx.listener(move |this, _: &DenyOrCloseFeedback, window, cx| {
                    if this.active_modal.is_some() {
                        this.dismiss_modal_if_open(cx);
                        return;
                    }
                    this.escape_card(run_esc.clone(), call_esc.clone(), window, cx);
                }),
            )
    }

    /// Attaches `ChatComposer` (+ conditional `composer_popup`) context and composer actions
    /// (`SteerOrSend`, `StopAndSend`, `ComposerPopupNext`, `ComposerPopupPrev`).
    pub(super) fn attach_composer_shortcuts(
        wrapper: Div,
        popup_open: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut composer_ctx = KeyContext::default();
        composer_ctx.add(contexts::CHAT_COMPOSER);
        if popup_open {
            composer_ctx.add(contexts::COMPOSER_POPUP);
        }
        wrapper
            .key_context(composer_ctx)
            .on_action(cx.listener(|this, _: &SteerOrSend, window, cx| {
                if textarea_is_composing(&this.composer, window, cx) {
                    cx.propagate();
                    return;
                }
                if this.triggers.is_open() {
                    this.close_trigger_popup(false, cx);
                }
                if this.is_run_active() {
                    this.steer_active_run(window, cx);
                } else {
                    this.send_message(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &StopAndSend, window, cx| {
                if textarea_is_composing(&this.composer, window, cx) {
                    cx.propagate();
                    return;
                }
                this.stop_and_send(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ComposerPopupNext, window, cx| {
                if this.triggers.is_open()
                    && !this.triggers.flat_actions.is_empty()
                    && !textarea_is_composing(&this.composer, window, cx)
                {
                    this.move_trigger_selection(1, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ComposerPopupPrev, window, cx| {
                if this.triggers.is_open()
                    && !this.triggers.flat_actions.is_empty()
                    && !textarea_is_composing(&this.composer, window, cx)
                {
                    this.move_trigger_selection(-1, cx);
                } else {
                    cx.propagate();
                }
            }))
    }

    pub fn handle_focus_composer_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    pub fn handle_stop_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_run_active() {
            return false;
        }
        self.stop_active_run(cx);
        true
    }

    pub fn handle_new_session_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_mode = ChatSidebarMode::Time;
        self.create_session(cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    pub fn handle_find_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_collapsed {
            self.restore_sidebar(cx);
        }
        if self.sidebar_mode == ChatSidebarMode::Trash {
            self.set_sidebar_mode(ChatSidebarMode::Time, cx);
        }
        self.search_input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        cx.notify();
    }

    pub fn handle_cycle_session_shortcut(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let len = self.sessions.len();
        if len < 2 {
            return false;
        }
        let next_idx = match self
            .sessions
            .iter()
            .position(|s| s.id == self.thread.session_id)
        {
            Some(cur) => (cur as isize + delta).rem_euclid(len as isize) as usize,
            None if delta >= 0 => 0,
            None => len - 1,
        };
        let next_id = self.sessions[next_idx].id.clone();
        self.open_session(next_id, cx);
        true
    }

    pub fn handle_rename_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.thread.session_id.is_empty() {
            return false;
        }
        let title = if self.thread.title.trim().is_empty() {
            crate::ui::tr(cx).chat().header_new_chat().to_owned()
        } else {
            self.thread.title.clone()
        };
        self.modal_input.update(cx, |s, cx| {
            s.set_value(title, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.active_modal = Some(ChatModal::RenameSession {
            session_id: self.thread.session_id.clone(),
        });
        cx.notify();
        true
    }

    /// `⇧⌘O` / `Ctrl+Shift+O`: cycles execution mode through
    /// Auto-approve read-only → Ask every time → Plan (always skipping Full access).
    pub fn cycle_chat_mode(&mut self, cx: &mut Context<Self>) {
        if self.plan_mode {
            self.set_plan_mode(false, cx);
            if let Some(session) = &mut self.session {
                session.permission_mode = ToolApproval::AutoReadOnly;
            }
            self.set_permission_mode(ToolApproval::AutoReadOnly, cx);
            return;
        }
        let current = self
            .session
            .as_ref()
            .map(|s| s.permission_mode)
            .unwrap_or_default();
        match current {
            ToolApproval::AutoReadOnly => {
                if let Some(session) = &mut self.session {
                    session.permission_mode = ToolApproval::Ask;
                }
                self.set_permission_mode(ToolApproval::Ask, cx);
            }
            ToolApproval::Ask => {
                self.set_plan_mode(true, cx);
            }
            ToolApproval::AutoAll => {
                if let Some(session) = &mut self.session {
                    session.permission_mode = ToolApproval::AutoReadOnly;
                }
                self.set_permission_mode(ToolApproval::AutoReadOnly, cx);
            }
        }
    }

    fn set_plan_mode(&mut self, next: bool, cx: &mut Context<Self>) {
        self.plan_mode = next;
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            cx.notify();
            return;
        }
        let sid_check = sid.clone();
        let task = spawn_async_into(
            cx,
            move |state| async move { agent_plan_set_impl(&state, &sid, next).await },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(on) => this.plan_mode = on,
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
        cx.notify();
    }

    /// `⇧⌘↵` / `Ctrl+Shift+Enter`: stops the active turn (if any) and sends the composer payload
    /// immediately without queuing.
    pub fn stop_and_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_queue_id.is_some() {
            self.save_edited_queued_turn(window, cx);
            return;
        }
        if !self.is_run_active() {
            self.send_message(window, cx);
            return;
        }
        let (raw_text, skills, contexts, draft_backup) = self.extract_composer_payload(cx);
        if self.is_submit_empty(&raw_text, &skills, &contexts) {
            return;
        }
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            self.stop_active_run(cx);
            self.send_message(window, cx);
            return;
        }
        let (text, diff_comments_backup) = self.prepend_diff_comments_with_backup(raw_text);
        let atts_backup = std::mem::take(&mut self.pending_attachments);
        let attachment_ids: Vec<String> = atts_backup.iter().map(|a| a.id.clone()).collect();
        let backup = ComposerSubmitBackup {
            draft: draft_backup,
            attachments: atts_backup,
            diff_comments: diff_comments_backup,
        };
        let active_run_id = self
            .thread
            .active_run
            .as_ref()
            .filter(|r| r.status.is_active())
            .map(|r| r.run_id.clone());

        self.close_trigger_popup(false, cx);
        self.plan_revising = false;
        self.last_approval_notice = None;
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        self.reset_composer_placeholder(window, cx);
        self.drafts.set(&sid, String::new());
        runtime(cx).save_chat_drafts(&self.drafts);

        self.thread.active_run = None;
        self.thread.pending_approvals.clear();
        self.thread.open_gates.clear();
        self.thread.cost_pause = None;
        self.thread.last_error = None;
        self.status_msg = None;
        self.pending_user_text = Some(text.clone());
        self.submitting_sessions.insert(sid.clone());
        self.run_started_at = Some(Instant::now());
        self.start_elapsed_ticker(cx);
        self.list_state.set_follow_mode(FollowMode::Tail);
        self.ensure_subscribed(&sid, cx);
        cx.notify();

        let rt_state = runtime(cx).state().clone();
        let sid_stop = sid.clone();
        let sid_cb = sid.clone();
        let task = cx.spawn(async move |this, cx| {
            let st_stop = rt_state.clone();
            let sid_for_stop = sid_stop.clone();
            cx.background_executor()
                .spawn(async move {
                    let target_run = active_run_id.or_else(|| {
                        st_stop
                            .agent
                            .runs
                            .active_for_session(&sid_for_stop)
                            .map(|r| r.run_id.clone())
                    });
                    if let Some(run_id) = target_run
                        && !agent_run_stop_impl(&st_stop, &run_id)
                    {
                        log_line(
                            LogLevel::Warn,
                            "chat.stop_and_send",
                            &format!(
                                "stop requested for run {run_id}, but no active run was stopped"
                            ),
                        );
                    }
                })
                .await;
            for _ in 0..150 {
                if rt_state.agent.runs.active_for_session(&sid_stop).is_none() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(15))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.thread.session_id != sid_cb {
                    this.submitting_sessions.remove(&sid_cb);
                    this.save_backup_draft_for_session(&sid_cb, &backup.draft, cx);
                    return;
                }
                this.dispatch_run(
                    sid,
                    text,
                    attachment_ids,
                    skills,
                    contexts,
                    backup,
                    false,
                    cx,
                );
            });
        });
        self._tasks.push(task);
    }
}
