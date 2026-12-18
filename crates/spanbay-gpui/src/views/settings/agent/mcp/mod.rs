//! Settings › Agent › MCP Servers (`SettingsSection::Mcp`) native GPUI view.
//!
//! Structured as a self-contained three-route sub-controller (`List` | `New` | `Detail(id)`)
//! backed by the headless ViewModel in `spanbay_desktop::state::mcp_settings`, live status
//! streaming via `agent_mcp_subscribe`, and centered confirmation modals.

mod actions;
mod actions_tools;
mod detail;
mod form;
mod form_state;
mod json_order;
mod list;
mod logs;
mod modals;
mod validation;

use std::collections::BTreeMap;

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div, px, relative,
};
use spanbay_desktop::core::agent::mcp::{
    AgentMcpServerView, McpServerStatus, McpStreamEvent, McpTrustState,
};
use spanbay_desktop::core::app::{
    AgentToolEntry, AppState, agent_mcp_last_seq, agent_mcp_subscribe, agent_mcp_unsubscribe,
    settings_get,
};
use spanbay_desktop::core::model::Sequenced;
use spanbay_desktop::core::model::agent::AgentMcpServer;
use spanbay_desktop::core::model::agent::permissions::PermissionAction;
use spanbay_desktop::state::{
    McpEditMode, McpJsonSecretMask, McpModal, McpPageRoute, McpTransportKind,
    apply_mcp_status_event,
};
use spanbay_desktop::streams::channel_sink;

use crate::bridge::{runtime, subscribe_stream_into};
use crate::ui::{
    CodeLanguage, EditorState, InputEvent, InputState, Tone, alert_banner, btn_secondary,
    new_code_editor_state, v_col,
};

use super::AgentSettingsView;
use super::widgets::flash_banner;

/// One dynamic key-value row in the Form editor (env var or HTTP/SSE header).
pub(super) struct KvInputRow {
    pub id: u64,
    pub key_input: Entity<InputState>,
    pub val_input: Entity<InputState>,
    /// Masked hint (`"••••9f2a"` or `"••••"`) while the stored secret has not been replaced.
    pub saved_mask: Option<String>,
    /// Original key name locked while `saved_mask` is active so secret slots cannot drift.
    pub saved_key: Option<String>,
    /// Original `{{secret:...}}` placeholder preserved verbatim unless replaced.
    pub kept_placeholder: Option<String>,
}

/// One frozen save entry carrying its own per-entry confirmation state.
#[derive(Clone)]
pub(super) struct BatchSaveEntry {
    pub server: AgentMcpServer,
    pub timeout_s: Option<u32>,
    pub was_new: bool,
    pub clear_missing_timeout: bool,
    pub confirmed: bool,
}

/// Deferred save payload waiting on the centered stdio launch confirmation modal.
pub(super) enum PendingStdioSave {
    Entries {
        entries: Vec<BatchSaveEntry>,
        next_index: usize,
    },
    ToggleEnable {
        server: AgentMcpServer,
    },
}

/// Stateful controller for Settings › Agent › MCP Servers.
pub struct McpSettingsView {
    pub(super) parent: Entity<AgentSettingsView>,
    pub route: McpPageRoute,
    pub edit_mode: McpEditMode,
    pub servers: Vec<AgentMcpServerView>,
    pub tools: Vec<AgentToolEntry>,
    pub tool_policies: BTreeMap<String, PermissionAction>,
    pub timeouts: BTreeMap<String, u32>,

    // List controls
    pub search_input: Entity<InputState>,
    // Shared New / Detail form state
    pub name_input: Entity<InputState>,
    pub transport: McpTransportKind,
    pub timeout_input: Entity<InputState>,
    pub command_input: Entity<InputState>,
    pub args_input: Entity<InputState>,
    pub url_input: Entity<InputState>,
    pub headers_json_input: Entity<EditorState>,
    pub json_input: Entity<EditorState>,
    pub env_open: bool,
    pub headers_open: bool,
    pub(super) preserved_cwd: Option<String>,
    pub(super) env_rows: Vec<KvInputRow>,
    pub(super) header_rows: Vec<KvInputRow>,
    pub(super) next_row_id: u64,
    pub(super) last_command_len: usize,
    pub(super) suppress_cmd_split: bool,
    pub(super) auto_split_notice: bool,
    pub(super) field_errors: BTreeMap<&'static str, String>,
    pub(super) json_error: Option<String>,
    pub(super) json_preview: Option<(usize, String)>,
    pub(super) json_secret_masks: Vec<McpJsonSecretMask>,

    // Detail state
    pub(super) tools_page: usize,
    pub(super) logs_open: bool,
    pub(super) logs_page: usize,
    pub(super) logs: BTreeMap<String, Vec<String>>,
    pub(super) testing_id: Option<String>,
    pub(super) test_error: Option<String>,

    // Modals, feedback & loading
    pub modal: Option<McpModal>,
    pub(super) pending_stdio_save: Option<PendingStdioSave>,
    pub(super) saving: bool,
    pub(super) loading: bool,
    pub(super) load_error: Option<String>,
    pub flash: Option<(Tone, String)>,

    // Tasks & live stream
    _subscriptions: Vec<Subscription>,
    _status_task: Option<Task<()>>,
    status_sub_id: Option<u64>,
    state_ref: AppState,
    pub(super) reload_gen: u64,
    pub(super) reload_servers_task: Option<Task<()>>,
    pub(super) reload_tools_task: Option<Task<()>>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl Drop for McpSettingsView {
    fn drop(&mut self) {
        if let Some(sub_id) = self.status_sub_id.take() {
            let _ = agent_mcp_unsubscribe(&self.state_ref, sub_id);
        }
    }
}
impl McpSettingsView {
    pub fn new(
        parent: Entity<AgentSettingsView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let s = crate::ui::tr(cx).settings();
        let search_ph = s.mcp_search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_ph));
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("my-mcp-server"));
        let timeout_input = cx.new(|cx| InputState::new(window, cx).placeholder("120"));
        let command_input = cx.new(|cx| InputState::new(window, cx).placeholder("npx"));
        let args_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("-y @modelcontextprotocol/server-memory")
        });
        let url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://mcp.example.com/mcp"));
        let headers_json_input = new_code_editor_state(CodeLanguage::Json, window, cx);
        headers_json_input.update(cx, |ed, cx| {
            ed.set_placeholder(form_state::DEFAULT_HEADERS_JSON, window, cx);
            ed.set_value(form_state::DEFAULT_HEADERS_JSON, window, cx);
        });
        let json_input = new_code_editor_state(CodeLanguage::Json, window, cx);
        json_input.update(cx, |ed, cx| {
            ed.set_placeholder(form_state::SAMPLE_SINGLE_JSON, window, cx);
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(
                ev,
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur
            ) {
                cx.notify();
            }
        }));
        for input in [&name_input, &timeout_input, &url_input] {
            subscriptions.push(
                cx.subscribe(input, |this, _, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        this.field_errors.clear();
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    _ => {}
                }),
            );
        }
        subscriptions.push(cx.subscribe(&args_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(
            &headers_json_input,
            |this, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    this.field_errors.remove("headers");
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &command_input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => this.handle_command_changed(false, window, cx),
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.handle_command_changed(true, window, cx)
                }
                InputEvent::Focus => cx.notify(),
            },
        ));
        subscriptions.push(
            cx.subscribe(&json_input, |this, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change => this.validate_json_live(cx),
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            }),
        );

        let state_ref = runtime(cx).state().clone();
        let timeouts = settings_get(&state_ref).ai.agent.mcp_call_timeout_s.clone();

        let mut view = Self {
            parent,
            route: McpPageRoute::List,
            edit_mode: McpEditMode::Form,
            servers: Vec::new(),
            tools: Vec::new(),
            tool_policies: BTreeMap::new(),
            timeouts,
            search_input,
            name_input,
            transport: McpTransportKind::Stdio,
            timeout_input,
            command_input,
            args_input,
            url_input,
            headers_json_input,
            json_input,
            env_open: false,
            headers_open: false,
            preserved_cwd: None,
            env_rows: Vec::new(),
            header_rows: Vec::new(),
            next_row_id: 1,
            suppress_cmd_split: false,
            last_command_len: 0,
            auto_split_notice: false,
            field_errors: BTreeMap::new(),
            json_error: None,
            json_preview: None,
            json_secret_masks: Vec::new(),
            tools_page: 0,
            logs_open: false,
            logs_page: 0,
            logs: BTreeMap::new(),
            testing_id: None,
            test_error: None,
            modal: None,
            pending_stdio_save: None,
            saving: false,
            loading: false,
            load_error: None,
            flash: None,
            _subscriptions: subscriptions,
            _status_task: None,
            status_sub_id: None,
            state_ref,
            reload_gen: 0,
            reload_servers_task: None,
            reload_tools_task: None,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        view.start_status_stream(cx);
        view.reload(cx);
        view
    }

    fn start_status_stream(&mut self, cx: &mut Context<Self>) {
        let rt = runtime(cx);
        let state = rt.state();
        let seq = agent_mcp_last_seq(state);
        let (sink, rx) = channel_sink::<Sequenced<McpStreamEvent>>();
        if let Ok(sub_id) = agent_mcp_subscribe(state, Some(seq), sink) {
            self.status_sub_id = Some(sub_id);
            self._status_task = Some(subscribe_stream_into(cx, rx, 16, |this, batch, cx| {
                let mut need_full_reload = false;
                let mut changed = false;
                for item in batch {
                    match item.event {
                        McpStreamEvent::Status(ev) => {
                            let (prev_count, was_running) = this
                                .servers
                                .iter()
                                .find(|s| s.server.id == ev.server_id)
                                .map_or((None, false), |s| {
                                    (s.tool_count, matches!(s.status, McpServerStatus::Running))
                                });
                            if apply_mcp_status_event(&mut this.servers, &ev) {
                                changed = true;
                            }
                            if ev.tool_count != prev_count
                                || (matches!(ev.status, McpServerStatus::Running) && !was_running)
                            {
                                need_full_reload = true;
                            }
                        }
                        McpStreamEvent::Gap { .. } => {
                            need_full_reload = true;
                        }
                    }
                }
                if need_full_reload {
                    this.reload(cx);
                } else if changed {
                    this.sync_parent_attention(cx);
                    cx.notify();
                }
            }));
        }
    }

    /// Dismisses an active MCP confirmation modal on Escape or backdrop/button close.
    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.modal.take().is_some() {
            let partial = matches!(
                self.pending_stdio_save.take(),
                Some(PendingStdioSave::Entries { next_index, .. }) if next_index > 0
            );
            if partial {
                self.reload(cx);
            } else {
                cx.notify();
            }
            return true;
        }
        false
    }

    /// Resets transient confirmation modals / errors when switching Settings tabs.
    pub fn reset_on_section_leave(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        self.pending_stdio_save = None;
        self.flash = None;
        self.testing_id = None;
        self.test_error = None;
        cx.notify();
    }

    /// Counts enabled MCP servers requiring attention (auth, review, drifted tools, or error).
    #[must_use]
    pub fn attention_count(&self) -> usize {
        self.servers
            .iter()
            .filter(|v| {
                v.server.enabled
                    && (matches!(
                        v.status,
                        McpServerStatus::NeedsAuth
                            | McpServerStatus::NeedsReview
                            | McpServerStatus::Error { .. }
                    ) || v.trust_state == Some(McpTrustState::NeedsReview))
            })
            .count()
    }

    /// Returns the trailing breadcrumb label for in-place `New` / `Detail` pages.
    #[must_use]
    pub fn sub_breadcrumb(&self, cx: &gpui_kit::App) -> Option<String> {
        match &self.route {
            McpPageRoute::List => None,
            McpPageRoute::New => Some(crate::ui::tr(cx).settings().mcp_title_new().to_owned()),
            McpPageRoute::Detail(id) => self
                .servers
                .iter()
                .find(|s| s.server.id == *id)
                .map(|s| s.server.name.clone()),
        }
    }

    pub(super) fn notify_parent(&self, cx: &mut Context<Self>) {
        self.parent.update(cx, |_, cx| cx.notify());
    }

    pub(super) fn has_active_error(&self) -> bool {
        !self.field_errors.is_empty()
            || self.json_error.is_some()
            || matches!(self.flash, Some((Tone::Danger, _)))
    }

    pub(super) fn sync_parent_attention(&self, cx: &mut Context<Self>) {
        let servers = self.servers.clone();
        self.parent.update(cx, |parent, cx| {
            if let Some(cfg) = parent.config.as_mut() {
                cfg.mcp_servers = servers;
            }
            cx.notify();
        });
    }

    pub(super) fn surface_card(cx: &gpui_kit::App) -> gpui_kit::Div {
        let p = crate::ui::palette(cx);
        v_col()
            .w_full()
            .rounded(px(12.0))
            .bg(crate::ui::to_hsla(p.surface))
            .border_1()
            .border_color(crate::ui::to_hsla(p.line_strong.composite_over(p.surface)))
            .overflow_hidden()
    }

    pub(super) fn pending_review_tools_for(sv: &AgentMcpServerView) -> Vec<String> {
        sv.drifted_tools.clone().unwrap_or_default()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn pending_task_count(&self) -> usize {
        self.pending_tasks.len()
    }
}

impl Render for McpSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = v_col()
            .w_full()
            .max_w(px(1080.0))
            .mx_auto()
            .gap(px(20.0))
            .pt(px(6.0))
            .px(px(4.0))
            .pb(px(4.0))
            .text_size(px(13.0))
            .font_weight(gpui_kit::FontWeight::NORMAL)
            .line_height(relative(1.45));

        if let Some((tone, msg)) = self.flash.clone() {
            root = root.child(flash_banner(
                tone,
                &msg,
                cx.listener(|this, _, _, cx| {
                    this.flash = None;
                    cx.notify();
                }),
                cx,
            ));
        }

        if let Some(err) = self.load_error.clone() {
            let retry = btn_secondary("mcp-load-retry", crate::ui::tr(cx).settings().data_retry())
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));
            root = root.child(alert_banner(
                Tone::Warning,
                err,
                Some(retry.into_any_element()),
                cx,
            ));
        }

        let body = match &self.route {
            McpPageRoute::List => list::render_list(self, window, cx).into_any_element(),
            McpPageRoute::New => form::render_new_page(self, window, cx).into_any_element(),
            McpPageRoute::Detail(id) => {
                detail::render_detail_page(self, id.clone(), window, cx).into_any_element()
            }
        };

        div()
            .w_full()
            .child(root.child(body))
            .children(modals::render_modal(self, window, cx))
    }
}
