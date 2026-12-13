//! Chat mutations, optimistic send/queue/auto-model binding, session lifecycle, and approval handlers.

use std::time::Instant;

use gpui_kit::{Context, FollowMode, Window};
use spanbay_desktop::core::agent::approvals::ApprovalAnswer;
use spanbay_desktop::core::agent::dto::{AgentRunInput, ContextRef, ContextUse};
use spanbay_desktop::core::app::{
    AgentPageRequest, agent_approval_answer_impl, agent_plan_set_impl, agent_run_continue_impl,
    agent_run_start_impl, agent_run_stop_impl, agent_session_create_impl, agent_session_get_impl,
    agent_session_update_impl, agent_workspace_info_impl, environment_list_impl,
};
use spanbay_desktop::core::model::agent::board::BoardMode;
use spanbay_desktop::core::model::agent::{
    AgentRole, AgentRunStatus, AgentSessionInput, AgentSessionPatch, ApprovalDecision,
    ApprovalScope,
};
use spanbay_desktop::state::{ChatThreadState, RunError, provisional_run_summary};

use crate::bridge::runtime;
use crate::ui::Tone;

use super::ChatView;
use super::actions_extra::{resolve_active_binding, start_error_text};
use super::composer_triggers_tokens::{ComposerSubmitBackup, draft_key};
use super::support::resolve_fallback_target;
use super::types::LastApprovalNotice;

impl ChatView {
    pub fn send_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_queue_id.is_some() {
            self.save_edited_queued_turn(window, cx);
            return;
        }
        let (raw_text, skills, mut contexts, draft_backup) = self.extract_composer_payload(cx);
        contexts.extend(self.handoff_context.as_ref().map(|h| h.reference.clone()));
        if raw_text.is_empty()
            && self.diff_comments.is_empty()
            && self.pending_attachments.is_empty()
            && contexts.is_empty()
            && skills.is_empty()
        {
            return;
        }
        // Route to steer BEFORE consuming diff_comments so open plan/question gates receive them.
        if !self.thread.open_gates.is_empty() {
            self.steer_active_run(window, cx);
            return;
        }
        // Queueing behind a running turn stays allowed: the core pauses the queue without a model.
        if !(self.is_submitting() || self.is_run_active()) && self.refuse_without_model(cx) {
            return;
        }
        let (text, diff_comments_backup) = self.prepend_diff_comments_with_backup(raw_text);
        let atts_backup = std::mem::take(&mut self.pending_attachments);
        let backup = ComposerSubmitBackup {
            draft: draft_backup,
            attachments: atts_backup,
            diff_comments: diff_comments_backup,
            handoff: self.handoff_context.take(),
        };
        self.close_trigger_popup(false, cx);
        if self.is_submitting() || self.is_run_active() {
            if !self.thread.session_id.is_empty() {
                self.composer
                    .update(cx, |c, cx| c.set_value("", window, cx));
                self.enqueue_turn(text, skills, contexts, backup, cx);
            } else {
                self.restore_composer_backup(backup);
            }
            return;
        }

        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        let sid = self.thread.session_id.clone();
        let attachment_ids: Vec<String> = backup.attachments.iter().map(|a| a.id.clone()).collect();
        self.submitting_sessions.insert(sid.clone());
        self.plan_revising = false;
        self.last_approval_notice = None;
        self.run_started_at = Some(Instant::now());
        self.start_elapsed_ticker(cx);
        self.thinking_started_at = None;
        self.thinking_ended_at = None;
        if self.has_later_messages {
            self.thread.messages.clear();
            self.thread.messages_version = self.thread.messages_version.wrapping_add(1);
            self.turn_inputs_version = self.turn_inputs_version.wrapping_add(1);
            self.has_later_messages = false;
            self.load_later_failed = false;
            self.loaded_earlier_once = false;
            self.resync(cx);
        }
        self.pending_user_text = Some(text.clone());
        self.collapsed_live_reasoning = false;
        self.thread.last_error = None;
        self.status_msg = None;
        self.list_state.set_follow_mode(FollowMode::Tail);
        cx.notify();

        if sid.is_empty() {
            // The text is on its way; a failed start puts it back through `backup`.
            self.drafts.set(draft_key(""), String::new());
            runtime(cx).save_chat_drafts(&self.drafts);
            let text_for_run = text;
            let active_ws = self.active_workspace_id.clone();
            let active_env = self.active_environment_id.clone();
            let want_plan = self.plan_mode;
            let epoch = self.stream_epoch;
            self.pending_tasks.spawn_blocking(
                cx,
                move |state| {
                    let target = resolve_fallback_target(state);
                    let (spanbay_workspace_id, spanbay_environment_id) =
                        resolve_active_binding(state, active_ws, active_env);
                    let session = agent_session_create_impl(
                        state,
                        AgentSessionInput {
                            target,
                            require_model: Some(true),
                            spanbay_workspace_id,
                            spanbay_environment_id,
                            ..AgentSessionInput::default()
                        },
                    )?;
                    let envs = session
                        .spanbay_workspace_id
                        .as_deref()
                        .and_then(|wid| environment_list_impl(state, wid.to_owned()).ok())
                        .unwrap_or_default();
                    let ws_info = session
                        .workspace_dir
                        .as_deref()
                        .and_then(|p| agent_workspace_info_impl(state, p).ok());
                    Ok::<_, spanbay_desktop::core::error::AppError>((session, envs, ws_info))
                },
                move |this, res, cx| {
                    this.submitting_sessions.remove("");
                    let stopped = this.tasks.stop_requested.as_deref() == Some("");
                    if stopped {
                        this.tasks.stop_requested = None;
                    }
                    if stopped && this.stream_epoch == epoch && this.thread.session_id.is_empty() {
                        // Stopped before the chat existed: open it with the message unsent.
                        if let Ok((session, _, _)) = res {
                            this.refresh_catalog(cx);
                            this.open_session(session.id, cx);
                        }
                        this.restore_composer_backup(backup);
                        cx.notify();
                        return;
                    }
                    if this.stream_epoch != epoch || !this.thread.session_id.is_empty() {
                        if let Ok((session, _, _)) = res {
                            this.save_backup_draft_for_session(&session.id, &backup.draft, cx);
                            this.refresh_catalog(cx);
                        }
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok((session, envs, ws_info)) => {
                            let id = session.id.clone();
                            this.submitting_sessions.insert(id.clone());
                            this.thread = ChatThreadState::new(id.clone(), session.title.clone());
                            this.environments = envs;
                            this.workspace_info = ws_info;
                            this.session = Some(session);
                            this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                            this.plan_mode = want_plan;
                            this.ensure_subscribed(&id, cx);
                            this.refresh_catalog(cx);
                            this.dispatch_run(
                                id,
                                text_for_run,
                                attachment_ids,
                                skills,
                                contexts,
                                backup,
                                want_plan,
                                cx,
                            );
                        }
                        Err(err) => {
                            this.run_started_at = None;
                            this.tick_task = None;
                            this.pending_user_text = None;
                            this.restore_composer_backup(backup);
                            let msg = start_error_text(&err, cx);
                            this.thread.last_error = Some(RunError {
                                message: msg.clone(),
                                failure: None,
                            });
                            this.status_msg = Some((Tone::Danger, msg));
                            cx.notify();
                        }
                    }
                },
            );
            return;
        }

        self.drafts.set(&sid, String::new());
        runtime(cx).save_chat_drafts(&self.drafts);
        self.ensure_subscribed(&sid, cx);
        self.dispatch_run(
            sid,
            text,
            attachment_ids,
            skills,
            contexts,
            backup,
            false,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn dispatch_run(
        &mut self,
        sid: String,
        text: String,
        attachment_ids: Vec<String>,
        skills: Vec<String>,
        contexts: Vec<ContextRef>,
        backup: ComposerSubmitBackup,
        enable_plan: bool,
        cx: &mut Context<Self>,
    ) {
        // A hand-off gets the larger "Ask agent" context budget.
        let context_use = if backup.handoff.is_some() {
            ContextUse::AskAgent
        } else {
            ContextUse::Mention
        };
        let needs_model = self.session.as_ref().is_none_or(|s| s.target.is_none());
        let needs_binding = self
            .session
            .as_ref()
            .is_none_or(|s| s.spanbay_workspace_id.is_none());
        let active_ws = needs_binding
            .then(|| self.active_workspace_id.clone())
            .flatten();
        let active_env = needs_binding
            .then(|| self.active_environment_id.clone())
            .flatten();
        let check_first_turn = !self.title_generated_sessions.contains(&sid);
        let sid_for_cb = sid.clone();
        let rt_bind = runtime(cx);
        // The board switch applies to the next turn only (PRD §5): it resets once the run started.
        let board_mode = self.board_mode;
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                let mut auto_session = None;
                let mut eligible_for_auto_title = false;
                let mut run_ws_id = None;
                let mut run_env_id = None;
                if needs_model || check_first_turn || active_ws.is_some() {
                    let sid_pre = sid.clone();
                    if let Ok(Ok((updated, eligible, ws_id, env_id))) = rt_bind
                        .run_state(move |st| {
                            let detail =
                                agent_session_get_impl(st, &sid_pre, AgentPageRequest::default())?;
                            let eligible = check_first_turn
                                && st.settings().ai.agent.auto_title
                                && !detail.session.title_locked
                                && detail.messages.iter().all(|m| m.role != AgentRole::User);
                            let mut updated = None;
                            if needs_model
                                && detail.session.target.is_none()
                                && let Some(target) = resolve_fallback_target(st)
                            {
                                let s = agent_session_update_impl(
                                    st,
                                    &sid_pre,
                                    AgentSessionPatch {
                                        target: Some(target),
                                        ..AgentSessionPatch::default()
                                    },
                                )?;
                                updated = Some(s);
                            }
                            let (ws_id, env_id) = if detail.session.spanbay_workspace_id.is_none() {
                                resolve_active_binding(st, active_ws, active_env)
                            } else {
                                (None, None)
                            };
                            Ok::<_, spanbay_desktop::core::error::AppError>((
                                updated, eligible, ws_id, env_id,
                            ))
                        })
                        .await
                    {
                        auto_session = updated;
                        eligible_for_auto_title = eligible;
                        run_ws_id = ws_id;
                        run_env_id = env_id;
                    }
                }
                // Without Plan the turn would run with full tools: a failed switch refuses it.
                let plan_set = if enable_plan {
                    agent_plan_set_impl(&state, &sid, true).await.map(|_| ())
                } else {
                    Ok(())
                };
                let sid_post = sid.clone();
                let bound_on_start = run_ws_id.is_some();
                let input = AgentRunInput {
                    session_id: sid,
                    text,
                    attachment_ids,
                    skills,
                    workspace_id: run_ws_id,
                    environment_id: run_env_id,
                    contexts,
                    context_use,
                    board_mode,
                };
                let res = match plan_set {
                    Ok(()) => agent_run_start_impl(&state, input).await,
                    Err(err) => Err(err),
                };
                let mut provisional_title = None;
                let mut bound_refresh = None;
                if res.is_ok()
                    && (eligible_for_auto_title || bound_on_start)
                    && let Ok(Ok((after, envs))) = rt_bind
                        .run_state(move |st| {
                            let after =
                                agent_session_get_impl(st, &sid_post, AgentPageRequest::default())?;
                            let envs = if bound_on_start {
                                after
                                    .session
                                    .spanbay_workspace_id
                                    .as_deref()
                                    .and_then(|wid| environment_list_impl(st, wid.to_owned()).ok())
                                    .unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            Ok::<_, spanbay_desktop::core::error::AppError>((after, envs))
                        })
                        .await
                {
                    if eligible_for_auto_title && !after.session.title_locked {
                        provisional_title = Some(after.session.title.clone());
                    }
                    if bound_on_start {
                        bound_refresh = Some((after.session, envs));
                    }
                }
                (res, auto_session, provisional_title, bound_refresh)
            },
            move |this, (res, auto_session, provisional_title, bound_refresh), cx| {
                this.submitting_sessions.remove(&sid_for_cb);
                let stop_requested =
                    this.tasks.stop_requested.as_deref() == Some(sid_for_cb.as_str());
                if stop_requested {
                    this.tasks.stop_requested = None;
                }
                if let Some((bound_session, envs)) = bound_refresh
                    && this.thread.session_id == bound_session.id
                {
                    this.session = Some(bound_session);
                    this.environments = envs;
                } else if let Some(updated) = auto_session
                    && this.thread.session_id == updated.id
                {
                    this.session = Some(updated);
                }
                this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                match res {
                    Ok(started) => {
                        if stop_requested {
                            this.stop_run_by_id(started.run_id.clone(), cx);
                        }
                        if this.thread.session_id == sid_for_cb && this.board_mode == board_mode {
                            this.board_mode = BoardMode::Auto;
                        }
                        if let Some(provisional) = provisional_title
                            && this.title_generated_sessions.insert(sid_for_cb.clone())
                        {
                            this.apply_session_title_locally(&sid_for_cb, &provisional, false);
                            this.spawn_auto_title_upgrade(
                                sid_for_cb.clone(),
                                Some(provisional),
                                cx,
                            );
                        }
                        if this.thread.session_id == sid_for_cb {
                            this.latest_session_run_id = Some(started.run_id.clone());
                            // Seed `active_run` if `RunStarted` has not arrived yet (e.g.
                            // `dispatch_run` beat `ensure_subscribed`) so Stop/Steer/queue work.
                            if this
                                .thread
                                .active_run
                                .as_ref()
                                .is_none_or(|r| r.run_id != started.run_id && !r.status.is_active())
                            {
                                this.thread.active_run = Some(provisional_run_summary(
                                    started.run_id,
                                    sid_for_cb.clone(),
                                    AgentRunStatus::Queued,
                                    this.session.as_ref().and_then(|s| s.target.clone()),
                                    None,
                                    0,
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        if this.thread.session_id != sid_for_cb {
                            this.save_backup_draft_for_session(&sid_for_cb, &backup.draft, cx);
                            cx.notify();
                            return;
                        }
                        this.run_started_at = None;
                        this.tick_task = None;
                        this.pending_user_text = None;
                        this.restore_composer_backup(backup);
                        let msg = start_error_text(&err, cx);
                        this.thread.last_error = Some(RunError {
                            message: msg.clone(),
                            failure: None,
                        });
                        this.status_msg = Some((Tone::Danger, msg));
                    }
                }
                cx.notify();
            },
        );
    }
    pub fn stop_active_run(&mut self, cx: &mut Context<Self>) {
        let active_run_id = self
            .thread
            .active_run
            .as_ref()
            .filter(|r| r.status.is_active())
            .map(|r| r.run_id.clone());
        let sid = self.thread.session_id.clone();
        if active_run_id.is_none() && self.submitting_sessions.contains(&sid) {
            // The chat or its run is still being created: stop the run as soon as it exists.
            self.tasks.stop_requested = Some(sid.clone());
            if sid.is_empty() {
                self.submitting_sessions.remove("");
                self.pending_user_text = None;
                self.run_started_at = None;
                self.tick_task = None;
            }
            cx.notify();
            return;
        }
        if active_run_id.is_none() && sid.is_empty() {
            self.tick_task = None;
            cx.notify();
            return;
        }
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let id = active_run_id.or_else(|| {
                    state
                        .agent
                        .runs
                        .active_for_session(&sid)
                        .map(|r| r.run_id.clone())
                });
                id.is_some_and(|run_id| agent_run_stop_impl(state, &run_id))
            },
            |this, stopped, cx| {
                if !stopped {
                    this.status_msg = Some((
                        Tone::Warning,
                        crate::ui::tr(cx).chat().act_no_active_run().into(),
                    ));
                    cx.notify();
                }
            },
        );
    }

    pub fn continue_cost_pause(&mut self, run_id: String, proceed: bool, cx: &mut Context<Self>) {
        let sid_check = self.thread.session_id.clone();
        let run_check = run_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_run_continue_impl(state, &run_id, proceed),
            move |this, _, cx| {
                if this.thread.session_id == sid_check
                    && this
                        .thread
                        .cost_pause
                        .as_ref()
                        .is_some_and(|p| p.run_id == run_check)
                {
                    this.thread.cost_pause = None;
                    cx.notify();
                }
            },
        );
    }

    pub fn answer_approval_ext(
        &mut self,
        run_id: String,
        call_id: String,
        decision: ApprovalDecision,
        scope: ApprovalScope,
        cx: &mut Context<Self>,
    ) {
        let answer = ApprovalAnswer {
            decision,
            scope,
            message: None,
            edited_arguments: None,
        };
        self.send_approval_answer(run_id, call_id, answer, cx);
    }

    pub(super) fn send_approval_answer(
        &mut self,
        run_id: String,
        call_id: String,
        answer: ApprovalAnswer,
        cx: &mut Context<Self>,
    ) {
        let sid_check = self.thread.session_id.clone();
        let rid_done = run_id.clone();
        let cid_done = call_id.clone();
        let notice = LastApprovalNotice {
            call_id: call_id.clone(),
            decision: answer.decision,
            scope: answer.scope,
            reason: answer.message.clone(),
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_approval_answer_impl(state, &run_id, &call_id, answer),
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(true) => {
                        this.last_approval_notice = Some(notice);
                        this.thread
                            .pending_approvals
                            .retain(|a| !(a.run_id == rid_done && a.call_id == cid_done));
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                    }
                    Ok(false) => {
                        this.thread
                            .pending_approvals
                            .retain(|a| !(a.run_id == rid_done && a.call_id == cid_done));
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                    }
                    Err(err) => {
                        this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Banner "Retry": reruns the session's last turn (never an earlier search slice end).
    pub(super) fn retry_last_turn(&mut self, cx: &mut Context<Self>) {
        let target_id = if self.has_later_messages {
            self.session
                .as_ref()
                .and_then(|s| s.last_message_id.clone())
        } else {
            self.thread
                .messages
                .last()
                .map(|m| m.id.clone())
                .or_else(|| {
                    self.session
                        .as_ref()
                        .and_then(|s| s.last_message_id.clone())
                })
        };
        if let Some(id) = target_id {
            self.thread.last_error = None;
            if self.has_later_messages {
                self.thread.messages.clear();
                self.thread.messages_version = self.thread.messages_version.wrapping_add(1);
                self.turn_inputs_version = self.turn_inputs_version.wrapping_add(1);
                self.has_later_messages = false;
                self.load_later_failed = false;
                self.loaded_earlier_once = false;
                self.list_state.set_follow_mode(FollowMode::Tail);
                self.resync(cx);
            }
            self.retry_message(id, cx);
        }
    }
}
