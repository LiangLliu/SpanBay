//! Long-lived core streams the shell follows for its whole life. Each one resubscribes with
//! backoff when it closes and then re-reads the state it mirrors.

use gpui_kit::{Context, Task};
use spanbay_desktop::core::agent::attention::AgentAttention;
use spanbay_desktop::core::agent::dto::BoardEvent;
use spanbay_desktop::core::app::{
    agent_attention_subscribe_impl, agent_board_subscribe_impl, llm_subscribe_impl,
    settings_get_impl, settings_subscribe_impl,
};
use spanbay_desktop::core::llm::events::LlmEvent;
use spanbay_desktop::core::model::events::Sequenced;
use spanbay_desktop::core::model::settings::{SettingsEvent, SidebarMode};
use spanbay_desktop::i18n::resolve_language;

use super::AppShell;
use crate::app::actions::bind_keys_and_menus;
use crate::bridge::{runtime, subscribe_stream_resilient};
use crate::ui::apply_language;

impl AppShell {
    pub(super) fn subscribe_core_streams(cx: &mut Context<Self>) -> Vec<Task<()>> {
        vec![
            // Attention snapshots: `from_seq: None` replays the latest one on every resubscribe.
            subscribe_stream_resilient(
                cx,
                "agent attention",
                16,
                |state, sink| agent_attention_subscribe_impl(state, None, sink),
                |this, batch: Vec<Sequenced<AgentAttention>>, cx| {
                    if let Some(last) = batch.into_iter().last() {
                        this.state.attention = last.event;
                        let approvals = this.state.attention.approvals.clone();
                        this.workflow_modal
                            .update(cx, |m, cx| m.set_approvals(approvals, cx));
                        this.refresh_running_work(cx);
                        cx.notify();
                    }
                },
                |this, cx| this.refresh_running_work(cx),
            ),
            // Run board changes: the Runs cards, the open board modal and the chat header.
            subscribe_stream_resilient(
                cx,
                "run board",
                32,
                |state, sink| agent_board_subscribe_impl(state, None, sink),
                |this, batch: Vec<Sequenced<BoardEvent>>, cx| {
                    // One reload per batch: a burst of node updates costs one read per view.
                    let events: Vec<BoardEvent> = batch.into_iter().map(|e| e.event).collect();
                    this.on_board_batch(&events, cx);
                },
                |this, cx| {
                    if let Some(runs) = &this.modules.runs {
                        runs.update(cx, |r, cx| r.reload_all(cx));
                    }
                    cx.notify();
                },
            ),
            // LLM events keep the Gateway port and the Providers health dot live.
            subscribe_stream_resilient(
                cx,
                "llm",
                16,
                |state, sink| llm_subscribe_impl(state, sink, None),
                |this, batch: Vec<Sequenced<LlmEvent>>, cx| {
                    let any = |f: fn(&LlmEvent) -> bool| batch.iter().any(|seq| f(&seq.event));
                    let relevant = any(|e| {
                        matches!(
                            e,
                            LlmEvent::GatewayStatus { .. }
                                | LlmEvent::ProviderStatusChanged { .. }
                                | LlmEvent::ProvidersChanged
                                | LlmEvent::ClientsChanged
                                | LlmEvent::Gap { .. }
                        )
                    });
                    let envs_changed = any(|e| {
                        matches!(
                            e,
                            LlmEvent::EnvironmentsChanged { .. } | LlmEvent::Gap { .. }
                        )
                    });
                    let global_changed = any(|e| {
                        matches!(
                            e,
                            LlmEvent::GlobalContextChanged { .. } | LlmEvent::Gap { .. }
                        )
                    });
                    if relevant {
                        this.refresh_running_work(cx);
                        cx.notify();
                    }
                    if envs_changed || global_changed {
                        this.on_live_context_event(envs_changed, global_changed, cx);
                    }
                },
                |this, cx| {
                    this.refresh_running_work(cx);
                    this.on_live_context_event(true, true, cx);
                    cx.notify();
                },
            ),
            subscribe_stream_resilient(
                cx,
                "settings",
                8,
                settings_subscribe_impl,
                |this, _: Vec<SettingsEvent>, cx| this.on_settings_changed(cx),
                |this, cx| this.on_settings_changed(cx),
            ),
        ]
    }

    fn on_board_batch(&mut self, events: &[BoardEvent], cx: &mut Context<Self>) {
        self.modules.on_board_events(events, cx);
        self.workflow_modal
            .update(cx, |m, cx| m.on_board_events(events, cx));
        cx.notify();
    }

    fn on_settings_changed(&mut self, cx: &mut Context<Self>) {
        let next = settings_get_impl(runtime(cx).state());
        let prev_sidebar = self.state.settings.appearance.sidebar;
        let prev_shortcuts = self.state.settings.shortcuts.overrides.clone();
        let prev_lang = resolve_language(self.state.settings.general.language);
        self.state.settings = next;
        let next_lang = resolve_language(self.state.settings.general.language);
        if next_lang != prev_lang {
            apply_language(next_lang, cx);
            cx.refresh_windows();
        }
        if self.state.settings.appearance.sidebar != prev_sidebar {
            match self.state.settings.appearance.sidebar {
                SidebarMode::Expanded => {
                    self.state.sidebar_collapsed = false;
                    self.persist_local(cx);
                }
                SidebarMode::Rail => {
                    self.state.sidebar_collapsed = true;
                    self.persist_local(cx);
                }
                SidebarMode::Auto => {}
            }
        }
        if self.state.settings.shortcuts.overrides != prev_shortcuts {
            let overrides = self.state.settings.shortcuts.overrides.clone();
            bind_keys_and_menus(&overrides, cx);
            self.shortcuts_overlay
                .update(cx, |v, cx| v.sync_overrides(overrides, cx));
            cx.refresh_windows();
        }
        self.sync_mounted_views_settings(cx);
        self.reapply_theme(cx);
        cx.notify();
    }
}
