//! Extended Chat actions: Board/Trash loading, Plan & Question gates, Queue & Steer,
//! Attachments, Workspace/Folder binding, and Redacted Export.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::agent::attachments::attachment_parts;
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::agent::tools::ask_user::check_answer;
use spanbay_desktop::core::app::{
    AppState, PickedKind, agent_attachment_describe_path, agent_attachment_put_bytes,
    agent_attachment_put_path, agent_attachment_read_image, agent_question_answer, agent_queue_add,
    agent_queue_resume, agent_queue_steer, agent_run_steer, agent_session_bind_spanbay,
    agent_session_create, agent_session_list, agent_session_restore, environment_list,
    workspace_list,
};
use spanbay_desktop::core::error::{AppError, ErrorCode};
use spanbay_desktop::core::model::agent::board::BoardMode;
use spanbay_desktop::core::model::agent::{
    AgentAttachment, AgentQuestionAnswer, AgentSessionFilter, AgentSessionInput, AgentSessionPatch,
    AgentTarget,
};
use spanbay_desktop::services::{FilePickerSpec, HostDialog, RfdDialog};
use spanbay_desktop::state::RunError;

use crate::ui::Tone;

use super::ChatView;
use super::composer_triggers_tokens::ComposerSubmitBackup;
use super::support::resolve_fallback_target;
use super::types::ChatSidebarMode;
/// Validates `preferred_ws` / `preferred_env` against the live store so session creation and
/// run start bind to the active SpanBay workspace (and only an environment that belongs to it)
/// without failing if either was deleted or switched.
pub(super) fn resolve_active_binding(
    state: &AppState,
    preferred_ws: Option<String>,
    preferred_env: Option<String>,
) -> (Option<String>, Option<String>) {
    let Some(ws_id) = preferred_ws else {
        return (None, None);
    };
    let workspaces = workspace_list(state).unwrap_or_default();
    if !workspaces.iter().any(|w| w.id.as_str() == ws_id) {
        return (None, None);
    }
    let env_id = preferred_env.filter(|eid| {
        environment_list(state, ws_id.clone())
            .unwrap_or_default()
            .iter()
            .any(|e| e.id == *eid)
    });
    (Some(ws_id), env_id)
}

/// Ingests one picked or dropped file path into the attachment store, reading image bytes
/// through [`agent_attachment_read_image`] + [`agent_attachment_put_bytes`] and storing
/// PDFs/text via [`agent_attachment_put_path`].
pub(super) fn ingest_attachment_path(
    state: &AppState,
    path: &std::path::Path,
) -> Result<AgentAttachment, spanbay_desktop::core::error::AppError> {
    let desc = agent_attachment_describe_path(path)?;
    match desc.kind {
        PickedKind::Image => {
            let bytes = agent_attachment_read_image(state, std::path::Path::new(&desc.path))?;
            agent_attachment_put_bytes(state, &desc.name, "", &bytes, None)
        }
        PickedKind::Pdf | PickedKind::Text | PickedKind::Folder | PickedKind::Unsupported => {
            agent_attachment_put_path(state, &desc.path, Some(desc.name))
        }
    }
}
impl ChatView {
    pub fn create_session(&mut self, cx: &mut Context<Self>) {
        self.create_session_with_options(None, None, None, None, cx);
    }

    pub fn select_model(&mut self, target: AgentTarget, cx: &mut Context<Self>) {
        self.context_breakdown = None;
        if self.thread.session_id.is_empty() {
            self.create_session_with_options(Some(target), None, None, None, cx);
        } else {
            self.patch_session(
                AgentSessionPatch {
                    target: Some(target),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    pub(super) fn create_session_with_options(
        &mut self,
        explicit_target: Option<AgentTarget>,
        explicit_folder: Option<String>,
        explicit_ws: Option<String>,
        explicit_env: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let active_ws = explicit_ws.or_else(|| self.active_workspace_id.clone());
        let active_env = if active_ws == self.active_workspace_id {
            explicit_env.or_else(|| self.active_environment_id.clone())
        } else {
            explicit_env
        };
        let epoch = self.stream_epoch;
        let prev_sid = self.thread.session_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let target = explicit_target.or_else(|| resolve_fallback_target(state));
                let (spanbay_workspace_id, spanbay_environment_id) =
                    resolve_active_binding(state, active_ws, active_env);
                agent_session_create(
                    state,
                    AgentSessionInput {
                        target,
                        workspace_dir: explicit_folder,
                        spanbay_workspace_id,
                        spanbay_environment_id,
                        ..AgentSessionInput::default()
                    },
                )
            },
            move |this, res, cx| {
                match res {
                    Ok(session) => {
                        let id = session.id.clone();
                        this.refresh_catalog(cx);
                        if this.stream_epoch == epoch && this.thread.session_id == prev_sid {
                            this.open_session(id, cx);
                        }
                    }
                    Err(err) => {
                        let msg = err.message().to_owned();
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
    pub fn set_sidebar_mode(&mut self, mode: ChatSidebarMode, cx: &mut Context<Self>) {
        self.sidebar_mode = mode;
        match mode {
            ChatSidebarMode::Time => self.refresh_catalog(cx),
            ChatSidebarMode::Trash => self.load_trash(cx),
        }
        cx.notify();
    }

    pub fn load_trash(&mut self, cx: &mut Context<Self>) {
        self.trash_epoch = self.trash_epoch.wrapping_add(1);
        let epoch = self.trash_epoch;
        self.trash_loading_more = false;
        self.pending_tasks.spawn_blocking(
            cx,
            |state| {
                let filter = AgentSessionFilter {
                    deleted_only: true,
                    ..AgentSessionFilter::default()
                };
                agent_session_list(state, Some(filter), Some(50), None)
            },
            move |this, res, cx| {
                if this.trash_epoch != epoch {
                    return;
                }
                if let Ok(page) = res {
                    this.trash_sessions = page.sessions;
                    this.trash_next_cursor = page.next_cursor;
                }
                cx.notify();
            },
        );
    }

    pub fn restore_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_session_restore(state, &session_id),
            |this, res, cx| {
                match res {
                    Ok(restored) => {
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).chat().act_restored().into(),
                        ));
                        this.load_trash(cx);
                        this.refresh_catalog(cx);
                        this.open_session(restored.id, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn toggle_plan_mode(&mut self, cx: &mut Context<Self>) {
        self.set_plan_mode(!self.plan_mode, cx);
    }

    pub fn answer_question(
        &mut self,
        run_id: String,
        call_id: String,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        let sid_check = self.thread.session_id.clone();
        let choices = self
            .question_draft_choices
            .get(&call_id)
            .cloned()
            .unwrap_or_default();
        let other_raw = self
            .question_other_inputs
            .get(&call_id)
            .map(|q| q.input.read(cx).value().trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.question_other_input.read(cx).value().trim().to_owned());
        let other = (!other_raw.is_empty()).then_some(other_raw);
        let answer = if skipped {
            AgentQuestionAnswer {
                choices: Vec::new(),
                other: None,
                skipped: true,
            }
        } else {
            AgentQuestionAnswer {
                choices,
                other,
                skipped: false,
            }
        };
        if let Some((_, gate)) = self
            .thread
            .open_gates
            .iter()
            .find(|(_, g)| g.call_id == call_id)
            && let Err(e) = check_answer(gate, &answer)
        {
            self.status_msg = Some((Tone::Danger, e.message().to_owned()));
            cx.notify();
            return;
        }
        let cid_check = call_id.clone();
        // Choices and the typed answer stay until the core takes the answer.
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_question_answer(state, &run_id, &call_id, answer),
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(_) => {
                        this.question_draft_choices.remove(&cid_check);
                        if this.question_other_inputs.remove(&cid_check).is_none() {
                            // The fallback field is cleared on the next render (it needs the window).
                            this.tasks.question_reset = true;
                        }
                        this.thread
                            .open_gates
                            .retain(|(_, g)| g.call_id != cid_check);
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn enqueue_turn(
        &mut self,
        text: String,
        skills: Vec<String>,
        contexts: Vec<ContextRef>,
        backup: ComposerSubmitBackup,
        cx: &mut Context<Self>,
    ) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            self.restore_composer_backup(backup);
            return;
        }
        let sid_check = sid.clone();
        let parts = attachment_parts(&backup.attachments, &text);
        // The queued turn carries the board switch; like a direct send it resets once accepted.
        let board_mode = self.board_mode;
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                agent_queue_add(&state, &sid, parts, skills, &contexts, board_mode).await
            },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    if res.is_err() {
                        this.save_backup_draft_for_session(&sid_check, &backup.draft, cx);
                    }
                    return;
                }
                match res {
                    Ok(q) => {
                        if this.board_mode == board_mode {
                            this.board_mode = BoardMode::Auto;
                        }
                        this.thread.queued_turns = q;
                        this.reconcile_editing_queue_id(cx);
                        this.status_msg =
                            Some((Tone::Accent, crate::ui::tr(cx).chat().act_queued().into()));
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

    /// Steers the run behind the first waiting plan/question gate (the core settles that gate as a
    /// revision), else the active run.
    pub fn steer_active_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run_id) = self
            .thread
            .open_gates
            .first()
            .map(|(run_id, _)| run_id.clone())
            .or_else(|| self.thread.active_run.as_ref().map(|r| r.run_id.clone()))
        else {
            return;
        };
        let (raw_text, skills, mut contexts, draft_backup) = self.extract_composer_payload(cx);
        if self.is_submit_empty(&raw_text, &skills, &contexts) {
            return;
        }
        let (text, diff_comments_backup) = self.prepend_diff_comments_with_backup(raw_text);
        let atts = std::mem::take(&mut self.pending_attachments);
        let att_ids: Vec<String> = atts.iter().map(|a| a.id.clone()).collect();
        let handoff = self.handoff_context.take();
        if let Some(h) = &handoff
            && !contexts.contains(&h.reference)
        {
            contexts.push(h.reference.clone());
        }
        let backup = ComposerSubmitBackup {
            draft: draft_backup,
            attachments: atts,
            diff_comments: diff_comments_backup,
            handoff,
        };
        self.close_trigger_popup(false, cx);
        self.plan_revising = false;
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        self.reset_composer_placeholder(window, cx);
        let sid_check = self.thread.session_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_run_steer(state, &run_id, &text, &att_ids, skills, &contexts),
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    if !matches!(res, Ok(true)) {
                        this.save_backup_draft_for_session(&sid_check, &backup.draft, cx);
                    }
                    return;
                }
                match res {
                    Ok(true) => {
                        this.status_msg =
                            Some((Tone::Accent, crate::ui::tr(cx).chat().act_steered().into()));
                    }
                    Ok(false) => {
                        this.restore_composer_backup(backup);
                        this.status_msg = Some((
                            Tone::Warning,
                            crate::ui::tr(cx).chat().act_no_active_run().into(),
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
    pub fn queue_resume(&mut self, cx: &mut Context<Self>) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            return;
        }
        let sid_check = sid.clone();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_queue_resume(&state, &sid).await },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(q) => {
                        this.thread.queued_turns = q;
                        this.thread.queue_paused = false;
                        this.reconcile_editing_queue_id(cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn queue_steer(&mut self, queue_id: String, cx: &mut Context<Self>) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            return;
        }
        let sid_check = sid.clone();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_queue_steer(&state, &sid, &queue_id).await },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(true) => {}
                    Ok(false) => {
                        this.status_msg = Some((
                            Tone::Warning,
                            crate::ui::tr(cx).chat().act_no_active_run().into(),
                        ));
                    }
                    Err(e) => {
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let sid_check = self.thread.session_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let paths = RfdDialog.pick_files(&FilePickerSpec::default());
                let mut added = Vec::new();
                let mut first_err = None;
                for path in &paths {
                    match ingest_attachment_path(state, path) {
                        Ok(att) => added.push(att),
                        Err(e) if first_err.is_none() => first_err = Some(e),
                        Err(_) => {}
                    }
                }
                (added, first_err)
            },
            move |this, (added, first_err), cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                this.pending_attachments.extend(added);
                if let Some(err) = first_err {
                    this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                }
                cx.notify();
            },
        );
    }

    pub fn bind_workspace_env(
        &mut self,
        workspace_id: String,
        env_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            self.create_session_with_options(None, None, Some(workspace_id), env_id, cx);
            return;
        }
        let sid_check = sid.clone();
        let ws_for_envs = workspace_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let updated = agent_session_bind_spanbay(state, &sid, &workspace_id, env_id)?;
                let envs = environment_list(state, ws_for_envs).unwrap_or_default();
                Ok::<_, spanbay_desktop::core::error::AppError>((updated, envs))
            },
            move |this, res, cx| {
                match res {
                    Ok((updated, envs)) => {
                        if this.thread.session_id == sid_check {
                            this.session = Some(updated);
                            this.environments = envs;
                            this.reset_trigger_state(cx);
                            this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                        }
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn bind_folder_path(&mut self, dir: String, cx: &mut Context<Self>) {
        if self.thread.session_id.is_empty() {
            self.create_session_with_options(None, Some(dir), None, None, cx);
        } else {
            self.patch_session(
                AgentSessionPatch {
                    workspace_dir: Some(dir),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    pub fn pick_bound_folder(&mut self, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |_state| {
                RfdDialog
                    .pick_folder(None)
                    .map(|p| p.to_string_lossy().into_owned())
            },
            |this, picked, cx| {
                if let Some(dir) = picked {
                    this.bind_folder_path(dir, cx);
                }
            },
        );
    }

    /// Whether any enabled model can answer a chat; until one is, the composer does not send.
    pub(super) fn has_usable_model(&self) -> bool {
        self.available_models.iter().any(|m| m.enabled)
    }

    /// Refuses a send while no model is usable, with the hint where the composer shows status.
    pub(super) fn refuse_without_model(&mut self, cx: &mut Context<Self>) -> bool {
        if self.has_usable_model() {
            return false;
        }
        let hint = crate::ui::tr(cx).chat().composer_no_model_hint();
        self.status_msg = Some((Tone::Warning, hint.to_owned()));
        cx.notify();
        true
    }
}

/// The text of a refused turn start: the localized model hint for `NoModel`, else the core's.
pub(super) fn start_error_text(err: &AppError, cx: &gpui_kit::App) -> String {
    if err.code() == Some(ErrorCode::NoModel) {
        crate::ui::tr(cx).chat().composer_no_model_hint().to_owned()
    } else {
        err.message().to_owned()
    }
}
