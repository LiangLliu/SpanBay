//! Complete API & AI Request Workbench module (`NavModule::Requests`).
//!
//! Pure-Rust GPUI workbench implementing the full SpanBay Requests loop:
//! - Resizable Collection / Nested Folder / Request tree with create, rename, move, duplicate,
//!   delete + undo, agent-touched filter, and Import / Export
//! - Multi-tab isolated document workbench (HTTP/GraphQL requests, AI API requests, Collection
//!   Runner tabs, and Collection/Folder Settings tabs) with per-tab drafts, dirty-close guard,
//!   and workspace tab-session persistence
//! - Bidirectional URL ⇄ Query Params & Path Variables sync, full 8-scheme Auth + OAuth 2.0
//!   token card, 7-mode Body editor, Assertions + JSON Schema builder, Pre/Post Scripts with Boa
//!   compat lint, 7 per-field inheritable Network options, Markdown Docs + Response Examples
//! - Live HTTP & streaming AI execution with cancel, Production/Agent guards, timing waterfall,
//!   call-chain trace, JSONPath filter + extract-to-env, multi-model AI compare, `⌘J` Console
//!   drawer, and cross-module handoffs.

pub mod actions_ai;
pub mod actions_compare;
pub mod actions_crud;
pub mod actions_exec;
mod actions_open;
mod actions_reload;
pub mod actions_runner;
pub mod actions_tools;
pub mod actions_tree;
pub mod console;
pub mod container_settings;
pub mod editor_ai;
pub mod editor_ai_bar;
pub mod editor_assertions;
pub mod editor_auth;
pub mod editor_body;
pub mod editor_http;
pub mod editor_network;
pub mod editor_scripts_docs;
pub mod exec_support;
pub mod model;
pub mod model_ai;
pub mod model_tabs;
pub mod overlays;
pub mod overlays_create;
pub mod overlays_dialogs;
pub mod resp_ai;
pub mod resp_ai_tabs;
pub mod resp_http;
pub mod resp_http_tabs;
pub mod resp_http_timing;
pub mod runner_and_settings;
pub mod shortcuts;
pub mod sidebar;
pub mod sidebar_nodes;
mod sidebar_tree;
pub mod state_hydrate;
pub mod state_sync;
pub mod toolbar;
pub mod toolbar_url;
pub mod vars_popover;
pub mod widgets_init;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, atomic::AtomicU64};

use gpui_kit::{
    Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Task, Window, div, px,
};

use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::llm::records::ProviderModel;
use spanbay_desktop::core::model::script_result::ConsoleLevel;
use spanbay_desktop::core::model::settings::Settings;
use spanbay_desktop::core::model::{Folder, Request, SidebarRequest};
use spanbay_desktop::core::snippets::SnippetLanguage;
use spanbay_desktop::core::{
    app::{
        CollectionDto, EnvironmentDto, ProviderView, ResolvedVariable, UndoToken, settings_get_impl,
    },
    time,
};

use crate::bridge::runtime;
use crate::ui::{
    EditorState, InputState, ModelPickerState, TextareaState, Tone, UiIcon, btn_primary,
    btn_secondary, dismissible_banner, empty_state, empty_state_with_actions, h_resizable, h_row,
    icon_xs, palette, resizable_panel, to_hsla, v_col, v_resizable,
};

pub use model::{ActiveModal, NewMenuEntry, NewRequestKind, OpenTab, RequestsHandoff};
use model::{ConsoleRecord, RequestTabState};
use state_sync::default_auth_for_kind;

pub struct RequestsView {
    pub workspace_id: Option<String>,
    pub settings: Settings,
    pub collections: Vec<CollectionDto>,
    pub folders: Vec<Folder>,
    pub requests: Vec<SidebarRequest>,
    pub tree_index: model::SidebarTreeIndex,
    pub(super) sidebar_list_state: gpui_kit::ListState,
    sidebar_cache: RefCell<sidebar_tree::SidebarCache>,
    pub environments: Vec<EnvironmentDto>,
    pub active_env_id: Option<String>,
    pub resolved_vars: Vec<ResolvedVariable>,
    unresolved_cache: RefCell<Option<vars_popover::UnresolvedCache>>,
    pub var_pop_tab: usize,
    pub var_pop_search: Entity<InputState>,
    pub var_pop_edit_key: Option<(
        String,
        spanbay_desktop::core::model::VariableResolutionSource,
    )>,
    pub var_pop_edit_val: Entity<InputState>,
    pub providers: Vec<ProviderView>,
    pub models: Vec<ProviderModel>,

    // Sidebar state
    pub collapsed_nodes: HashSet<String>,
    pub agent_touched_only: bool,
    pub last_undo: Option<(UndoToken, String)>,
    pub new_menu_open: bool,
    pub new_menu_idx: usize,
    pub new_menu_focus: FocusHandle,

    // Multi-tab state
    pub tabs: Vec<OpenTab>,
    pub active_tab_id: Option<String>,

    // Shared active-tab editor widgets (hydrated on tab switch, snapshotted before leave)
    pub search_input: Entity<InputState>,
    pub name_input: Entity<InputState>,
    pub url_input: Entity<InputState>,
    pub kv_key_input: Entity<InputState>,
    pub kv_val_input: Entity<InputState>,
    pub kv_desc_input: Entity<InputState>,
    pub kv_file_input: Entity<InputState>,
    pub auth_f1: Entity<InputState>,
    pub auth_f2: Entity<InputState>,
    pub auth_f3: Entity<InputState>,
    pub auth_f4: Entity<InputState>,
    pub auth_f5: Entity<InputState>,
    pub auth_f6: Entity<InputState>,
    pub body_editor: Entity<EditorState>,
    pub gql_vars_editor: Entity<EditorState>,
    pub binary_path_input: Entity<InputState>,
    pub pre_script_editor: Entity<EditorState>,
    pub post_script_editor: Entity<EditorState>,
    pub docs_input: Entity<TextareaState>,
    pub net_timeout_input: Entity<InputState>,
    pub net_total_timeout_input: Entity<InputState>,
    pub net_retry_input: Entity<InputState>,
    pub net_max_redir_input: Entity<InputState>,
    pub net_proxy_input: Entity<InputState>,
    pub assert_target_input: Entity<InputState>,
    pub assert_val_input: Entity<InputState>,
    pub assert_target_kind: usize,
    pub assert_op_idx: usize,
    pub oauth_var_input: Entity<InputState>,

    // AI request widgets
    pub ai_model_picker: Entity<ModelPickerState>,
    pub ai_custom_url_input: Entity<InputState>,
    pub ai_custom_model_input: Entity<InputState>,
    pub ai_msg_new_input: Entity<TextareaState>,
    pub ai_temp_input: Entity<InputState>,
    pub ai_max_tok_input: Entity<InputState>,
    pub ai_top_p_input: Entity<InputState>,
    pub ai_tools_editor: Entity<EditorState>,
    pub ai_raw_editor: Entity<EditorState>,

    // Response widgets
    pub response_editor: Entity<EditorState>,
    pub response_line_count: usize,
    pub resp_filter_input: Entity<InputState>,

    // Runner & Container Settings widgets
    pub runner_iter_input: Entity<InputState>,
    pub runner_delay_input: Entity<InputState>,
    pub container_name_input: Entity<InputState>,
    pub container_desc_input: Entity<TextareaState>,
    pub container_var_key: Entity<InputState>,
    pub container_var_val: Entity<InputState>,
    pub container_var_secret: bool,
    pub container_pre_editor: Entity<EditorState>,
    pub container_post_editor: Entity<EditorState>,

    // Modal & snippet widgets
    pub active_modal: Option<ActiveModal>,
    pub snippet_lang: SnippetLanguage,
    pub snippet_editor: Entity<EditorState>,
    pub modal_name_input: Entity<InputState>,
    pub(super) focus_handle: FocusHandle,
    pub(super) modal_focus: FocusHandle,
    pub(super) modal_submitting: bool,
    pub(super) modal_submit_gen: u64,
    pub(super) modal_error: Option<String>,
    pub(super) modal_return_focus: Option<FocusHandle>,

    // Console & feedback
    pub console_open: bool,
    pub console_entries: Vec<ConsoleRecord>,
    pub console_page: usize,
    pub status_msg: Option<(Tone, String)>,
    pub(crate) pending_handoff: Cell<Option<RequestsHandoff>>,
    pub(super) pending_hydrate: bool,
    pub(super) pending_net_hydrate: bool,
    pub(super) hydrating: bool,
    pub(super) script_compat_cache: [Option<Vec<spanbay_desktop::core::app::ScriptCompatIssue>>; 2],
    pub(super) script_compat_generation: [u64; 2],
    pub(super) script_compat_timers: [Option<Task<()>>; 2],
    pub(super) script_compat_tasks: [Option<Task<()>>; 2],
    pub(super) reload_task: Option<Task<()>>,
    pub(super) pending_restore_tabs: bool,
    /// The launch's first tab restore finished (`general.restore_session` gates only that one).
    pub(super) session_restored: bool,
    pub(super) open_request_task: Option<Task<()>>,
    pub(super) open_request_generation: u64,
    pub(super) ai_catalog_task: Option<Task<()>>,
    pub(super) resolved_vars_task: Option<Task<()>>,
    pub(super) effective_auth_task: Option<Task<()>>,
    pub(super) tab_session_versions: HashMap<String, Arc<AtomicU64>>,
    pub(super) tab_session_write_lock: Arc<Mutex<()>>,
    pub(super) tab_session_failed: bool,
    pub(super) response_tasks: BTreeMap<String, crate::bridge::CancellableTask>,
    pub(super) snippet_task: Option<Task<()>>,
    pub(super) compare_est_task: Option<Task<()>>,
    pub(super) compare_stream_tasks: BTreeMap<String, Task<()>>,
    pub(super) tab_stream_tasks: BTreeMap<String, Task<()>>,
    _subscriptions: Vec<Subscription>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl RequestsView {
    pub fn set_workspace(&mut self, workspace_id: Option<String>, cx: &mut Context<Self>) {
        if self.workspace_id == workspace_id {
            return;
        }
        self.cancel_pending_open();
        self.snapshot_active_tab(cx);
        self.persist_tab_session(cx);
        self.reload_task = None;
        self.resolved_vars_task = None;
        self.effective_auth_task = None;
        self.pending_restore_tabs = workspace_id.is_some();
        self.workspace_id = workspace_id.clone();
        self.collections.clear();
        self.folders.clear();
        self.requests.clear();
        self.tree_index = model::SidebarTreeIndex::default();
        self.sidebar_list_state.reset(0);
        *self.sidebar_cache.borrow_mut() = sidebar_tree::SidebarCache::default();
        self.environments.clear();
        self.resolved_vars.clear();
        self.unresolved_cache.borrow_mut().take();
        for tab in &self.tabs {
            self.cancel_tab_execution(tab, cx);
        }
        self.tabs.clear();
        self.tab_stream_tasks.clear();
        self.response_tasks.clear();
        self.compare_stream_tasks.clear();
        self.active_tab_id = None;
        self.active_env_id = None;
        self.last_undo = None;
        self.new_menu_open = false;
        self.new_menu_idx = 0;
        self.active_modal = None;
        self.modal_submitting = false;
        self.modal_submit_gen = self.modal_submit_gen.wrapping_add(1);
        self.modal_error = None;
        self.modal_return_focus = None;
        if let Some(ws) = workspace_id {
            self.reload_workspace(ws, true, cx);
        }
        cx.notify();
    }

    /// Refreshes environments, settings, and AI provider/model catalogs when entering Requests.
    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        let next = settings_get_impl(runtime(cx).state());
        self.sync_settings(next, cx);
        self.reload_ai_catalog(cx);
        if let Some(ws) = self.workspace_id.clone() {
            self.reload_workspace_no_window(ws, cx);
        }
    }

    /// Live-syncs global settings (network defaults & code/editor prefs) into this mounted view.
    pub fn sync_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        let net_changed = self.settings.network != settings.network;
        let editor_changed = self.settings.editor != settings.editor
            || self.settings.appearance != settings.appearance;
        let tab_changed = self.settings.editor.tab_size != settings.editor.tab_size
            || self.settings.editor.indent_style != settings.editor.indent_style;
        self.settings = settings;
        if editor_changed {
            crate::ui::update_code_prefs(&self.settings.editor, &self.settings.appearance, cx);
        }
        if tab_changed {
            let spaces = self.settings.editor.tab_size;
            crate::ui::sync_editors_tab_size(
                &[
                    &self.body_editor,
                    &self.gql_vars_editor,
                    &self.pre_script_editor,
                    &self.post_script_editor,
                    &self.ai_tools_editor,
                    &self.ai_raw_editor,
                    &self.response_editor,
                    &self.container_pre_editor,
                    &self.container_post_editor,
                    &self.snippet_editor,
                ],
                spaces,
                cx,
            );
        }
        if net_changed {
            self.pending_net_hydrate = true;
        }
        cx.notify();
    }

    pub fn take_pending_handoff(&self) -> Option<RequestsHandoff> {
        self.pending_handoff.take()
    }

    pub fn emit_handoff(&self, handoff: RequestsHandoff, cx: &mut Context<Self>) {
        self.pending_handoff.set(Some(handoff));
        cx.notify();
    }

    pub fn push_console(
        &mut self,
        tag: &'static str,
        level: ConsoleLevel,
        summary: impl Into<String>,
        detail: Option<String>,
    ) {
        self.console_entries.push(ConsoleRecord {
            ts_ms: time::now_ms(),
            tag,
            level,
            summary: summary.into(),
            detail,
        });
        if self.console_entries.len() > 500 {
            let excess = self.console_entries.len() - 500;
            self.console_entries.drain(0..excess);
        }
    }

    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.new_menu_open {
            self.new_menu_open = false;
            cx.notify();
            return true;
        }
        if self.active_modal.take().is_some() {
            self.modal_submitting = false;
            self.modal_submit_gen = self.modal_submit_gen.wrapping_add(1);
            self.modal_error = None;
            cx.notify();
            return true;
        }
        false
    }

    /// Opens an externally supplied unsaved request draft (e.g. replayed from History or a Mock
    /// route's test request) in a fresh workbench tab and hydrates all inputs immediately.
    pub fn open_external_draft_request(
        &mut self,
        req: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_pending_open();
        self.snapshot_active_tab(cx);
        let tab_id = prefixed_uuid("tab-ext");
        let tab = RequestTabState::from_request(tab_id.clone(), req, false);
        self.tabs.push(OpenTab::Request(Box::new(tab)));
        self.active_tab_id = Some(tab_id);
        self.hydrate_active_tab(window, cx);
        self.persist_tab_session(cx);
        cx.notify();
    }
}

impl Render for RequestsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_hydrate {
            self.pending_hydrate = false;
            self.pending_net_hydrate = false;
            self.hydrate_active_tab(window, cx);
        } else if self.pending_net_hydrate {
            self.pending_net_hydrate = false;
            self.hydrate_network_inputs(window, cx);
        }
        if self.active_modal.is_none()
            && !self.new_menu_open
            && let Some(prev) = self.modal_return_focus.take()
        {
            let cur = window.focused(cx);
            let modal_inp_fh = self.modal_name_input.read(cx).focus_handle(cx);
            let in_modal = self.modal_focus.contains_focused(window, cx)
                || cur.as_ref() == Some(&modal_inp_fh);
            if cur.is_none() || in_modal {
                prev.focus(window, cx);
            }
        }
        let p = palette(cx);

        if self.workspace_id.is_none() {
            return empty_state(
                UiIcon::Send,
                crate::ui::tr(cx)
                    .requests()
                    .requests_no_workspace_selected(),
                crate::ui::tr(cx)
                    .requests()
                    .requests_select_or_create_a_workspace(),
                cx,
            )
            .track_focus(&self.focus_handle)
            .into_any_element();
        }

        let doc_tabbar = toolbar::render_doc_tabbar(self, cx);

        let main_body: gpui_kit::AnyElement = match self.active_tab() {
            Some(OpenTab::Request(tab)) if tab.is_ai() => v_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(toolbar::render_identity_strip(self, cx))
                .child(editor_ai::render_ai_url_strip(self, cx))
                .child(
                    v_col().flex_1().min_h_0().w_full().child(
                        v_resizable("req-ai-vert-split")
                            .child(
                                resizable_panel()
                                    .size(px(300.0))
                                    .size_range(px(160.0)..px(900.0))
                                    .child(editor_ai::render_ai_editor(self, cx)),
                            )
                            .child(
                                resizable_panel()
                                    .size_range(px(180.0)..px(2400.0))
                                    .child(resp_ai::render_ai_response(self, cx)),
                            ),
                    ),
                )
                .into_any_element(),
            Some(OpenTab::Request(_)) => v_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(toolbar::render_identity_strip(self, cx))
                .child(toolbar::render_http_url_strip(self, cx))
                .child(
                    v_col().flex_1().min_h_0().w_full().child(
                        v_resizable("req-http-vert-split")
                            .child(
                                resizable_panel()
                                    .size(px(290.0))
                                    .size_range(px(160.0)..px(900.0))
                                    .child(editor_http::render_http_editor(self, cx)),
                            )
                            .child(
                                resizable_panel()
                                    .size_range(px(180.0)..px(2400.0))
                                    .child(resp_http::render_http_response(self, cx)),
                            ),
                    ),
                )
                .into_any_element(),
            Some(OpenTab::Runner(_)) => {
                runner_and_settings::render_runner_tab(self, cx).into_any_element()
            }
            Some(OpenTab::Container(_)) => {
                runner_and_settings::render_container_settings_tab(self, cx).into_any_element()
            }
            None => empty_state_with_actions(
                UiIcon::Send,
                crate::ui::tr(cx)
                    .requests()
                    .requests_open_or_create_a_request(),
                crate::ui::tr(cx)
                    .requests()
                    .requests_pick_a_request_from_the(),
                Some(
                    h_row()
                        .gap(px(8.0))
                        .flex_wrap()
                        .justify_center()
                        .child(
                            btn_primary(
                                "req-empty-new-http",
                                crate::ui::tr(cx).requests().requests_new_http(),
                            )
                            .icon(icon_xs(UiIcon::Plus))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_new_request_tab(
                                        NewRequestKind::Http,
                                        None,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            btn_secondary(
                                "req-empty-new-ai",
                                crate::ui::tr(cx).requests().requests_new_ai_api(),
                            )
                            .icon(icon_xs(UiIcon::Sparkles))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_new_request_tab(
                                        NewRequestKind::AiApi,
                                        None,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            btn_secondary(
                                "req-empty-import-btn",
                                crate::ui::tr(cx).requests().requests_import(),
                            )
                            .icon(icon_xs(UiIcon::Upload))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_handoff
                                    .set(Some(RequestsHandoff::OpenImportExport {
                                        export_collection_id: None,
                                    }));
                                cx.notify();
                            })),
                        )
                        .into_any_element(),
                ),
                cx,
            )
            .into_any_element(),
        };

        let mut right_work = v_col()
            .size_full()
            .min_w_0()
            .bg(to_hsla(p.surface))
            .child(doc_tabbar);

        if let Some((tone, msg)) = &self.status_msg {
            right_work =
                right_work.child(div().px(px(12.0)).pt(px(6.0)).child(dismissible_banner(
                    "req-status-dismiss",
                    *tone,
                    msg.clone(),
                    cx.listener(|this, _, _, cx| {
                        this.status_msg = None;
                        cx.notify();
                    }),
                    cx,
                )));
        }

        right_work = right_work.child(main_body);

        if let Some(drawer) = console::render_console_drawer(self, cx) {
            right_work = right_work.child(drawer);
        }
        right_work = right_work.child(console::render_footer_bar(self, cx));

        let mut root = div()
            .relative()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(
                h_resizable("req-main-split")
                    .child(
                        resizable_panel()
                            .size(px(268.0))
                            .size_range(px(200.0)..px(400.0))
                            .child(sidebar::render_sidebar(self, cx)),
                    )
                    .child(resizable_panel().child(right_work)),
            );

        if let Some(modal) = overlays::render_active_modal(self, window, cx) {
            root = root.child(modal);
        }

        root.into_any_element()
    }
}
