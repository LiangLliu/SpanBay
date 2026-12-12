//! Shared `ChatView` queries and small helpers: the model catalog and fallback target, run
//! activity, shell hand-off, draft flush, IME state, modal dismissal and clipboard copies.

use std::collections::HashMap;

use gpui_kit::{Context, Focusable as _, Window};
use spanbay_desktop::core::app::{AppState, llm_model_list_impl, llm_provider_list_impl};
use spanbay_desktop::core::model::agent::{AgentSessionPatch, AgentTarget, ReasoningEffort};
use spanbay_desktop::core::model::settings::ToolApproval;
use spanbay_desktop::services::clipboard;

use crate::bridge::runtime;
use crate::ui::{Tone, textarea_is_composing};

use super::types::ChatModal;
use super::{ChatHandoff, ChatView, ModelOption, ProviderChatMeta};

pub(super) fn load_model_options(
    state: &AppState,
) -> (Vec<ModelOption>, HashMap<String, ProviderChatMeta>) {
    let providers = llm_provider_list_impl(state).unwrap_or_default();
    let models = llm_model_list_impl(state, None).unwrap_or_default();
    let mut meta = HashMap::with_capacity(providers.len());
    let mut provider_enabled = HashMap::with_capacity(providers.len());
    for p in &providers {
        provider_enabled.insert(p.id.as_str(), p.enabled);
        meta.insert(
            p.id.clone(),
            ProviderChatMeta {
                name: p.name.clone(),
                primary_protocol: p.primary_protocol,
                preset_id: p.preset_id.clone(),
                reasoning_request: p.quirks.reasoning_request,
            },
        );
    }
    let mut opts = Vec::with_capacity(models.len());
    for m in models {
        let pname = meta
            .get(&m.provider_id)
            .map_or_else(|| m.provider_id.clone(), |p| p.name.clone());
        let enabled = m.enabled
            && provider_enabled
                .get(m.provider_id.as_str())
                .copied()
                .unwrap_or(true);
        opts.push(ModelOption {
            provider_id: m.provider_id,
            provider_name: pname,
            model_id: m.model_id,
            enabled,
            context_tokens: m.context,
            reasoning: m.capabilities.reasoning.supported,
            tools: m.tools || m.capabilities.tools.supported,
            vision: m.vision || m.capabilities.vision.supported,
        });
    }
    opts.sort_by_key(|m| !m.enabled);
    (opts, meta)
}

pub(super) fn resolve_fallback_target(state: &AppState) -> Option<AgentTarget> {
    if let Some(target) = state.settings().ai.agent.default_target.clone() {
        return Some(target);
    }
    let (opts, _) = load_model_options(state);
    opts.iter().find(|m| m.enabled).map(ModelOption::target)
}

impl ChatView {
    pub fn is_run_active(&self) -> bool {
        self.is_submitting()
            || self
                .thread
                .active_run
                .as_ref()
                .is_some_and(|r| r.status.is_active())
            || !self.thread.streaming_text.is_empty()
            || !self.thread.streaming_reasoning.is_empty()
            || !self.thread.pending_tool_calls.is_empty()
            || !self.thread.pending_approvals.is_empty()
            || !self.thread.open_gates.is_empty()
            || self.thread.cost_pause.is_some()
    }

    /// Label of the model a chat without its own target will use: the same choice as
    /// [`resolve_fallback_target`] (the default target, else the first enabled model).
    #[must_use]
    pub fn auto_model_label(&self, cx: &gpui_kit::App) -> Option<String> {
        if !self.has_usable_model() {
            return None;
        }
        match runtime(cx)
            .state()
            .settings()
            .ai
            .agent
            .default_target
            .as_ref()
        {
            Some(target) => Some(self.format_target_label(target)),
            None => self
                .available_models
                .iter()
                .find(|m| m.enabled)
                .map(ModelOption::display_label),
        }
    }

    #[must_use]
    pub fn take_pending_handoff(&self) -> Option<ChatHandoff> {
        self.pending_handoff.take()
    }

    /// Persists the currently open chat session's composer draft before application exit.
    pub fn flush_active_draft(&mut self, cx: &gpui_kit::App) {
        let sid = self.thread.session_id.clone();
        self.save_composer_draft_for(&sid, cx);
    }

    /// Returns `true` when the chat composer is focused and inside an active IME composition.
    pub fn is_composer_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer.read(cx).focus_handle(cx).is_focused(window)
            && textarea_is_composing(&self.composer, window, cx)
    }

    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.triggers.is_open() {
            self.close_trigger_popup(true, cx);
            return true;
        }
        if self.active_modal.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Copies `text`; the status line says `done` only when the clipboard took it.
    pub(super) fn copy_to_clipboard(&mut self, text: &str, done: &str, cx: &mut Context<Self>) {
        self.status_msg = Some(match clipboard::set_text(text) {
            Ok(()) => (Tone::Success, done.to_owned()),
            Err(err) => (
                Tone::Danger,
                crate::ui::tr(cx).common().copy_failed(err.message()),
            ),
        });
        cx.notify();
    }

    pub fn request_permission_mode(&mut self, mode: ToolApproval, cx: &mut Context<Self>) {
        if mode == ToolApproval::AutoAll {
            self.active_modal = Some(ChatModal::FullAccessConfirm {
                acknowledged: false,
            });
            cx.notify();
        } else {
            self.set_permission_mode(mode, cx);
        }
    }

    pub fn set_permission_mode(&mut self, mode: ToolApproval, cx: &mut Context<Self>) {
        self.patch_session(
            AgentSessionPatch {
                permission_mode: Some(mode),
                ..Default::default()
            },
            cx,
        );
    }

    pub fn set_reasoning_effort(
        &mut self,
        effort: Option<ReasoningEffort>,
        cx: &mut Context<Self>,
    ) {
        self.patch_session(
            AgentSessionPatch {
                reasoning_effort: Some(effort),
                ..Default::default()
            },
            cx,
        );
    }

    pub fn toggle_web_enabled(&mut self, cx: &mut Context<Self>) {
        let next = !self.session.as_ref().is_some_and(|s| s.web_enabled);
        self.patch_session(
            AgentSessionPatch {
                web_enabled: Some(next),
                ..Default::default()
            },
            cx,
        );
    }

    pub fn toggle_pinned(&mut self, cx: &mut Context<Self>) {
        let next = !self
            .session
            .as_ref()
            .is_some_and(|s| s.pinned_at_ms.is_some());
        self.patch_session(
            AgentSessionPatch {
                pinned: Some(next),
                ..Default::default()
            },
            cx,
        );
    }

    pub fn save_instructions(&mut self, cx: &mut Context<Self>) {
        let text = self.instructions_input.read(cx).value().trim().to_owned();
        self.patch_session(
            AgentSessionPatch {
                instructions: Some(text),
                ..AgentSessionPatch::default()
            },
            cx,
        );
    }
}
